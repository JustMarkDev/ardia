#!/usr/bin/env python3
import contextlib
import datetime
import fcntl
import importlib.util
import io
import json
import os
import pathlib
import platform
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import xml.etree.ElementTree as ElementTree

REPO = pathlib.Path(__file__).resolve().parents[4]
LINUX = REPO / 'scripts/linux'
ARCH = LINUX / 'arch'
ELF = pathlib.Path(shutil.which('true') or '/usr/bin/true')
DIGEST = 'ab' * 32

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('linux_formats', LINUX / 'linux_formats.py')
formats = importlib.util.module_from_spec(spec)
spec.loader.exec_module(formats)


def run(*args):
    return subprocess.run([str(arg) for arg in args], capture_output=True, text=True)


class FakeFlatpakBuilder:
    def __init__(self, command, output='', returncode=0, on_start=None, stdout=None):
        self.args = command
        if on_start:
            on_start(command)
        self.stdout = stdout or io.StringIO(output)
        self.pid = 424242
        self.returncode = None
        self.exit_code = returncode

    def poll(self):
        return self.wait()

    def wait(self, timeout=None):
        self.returncode = self.exit_code
        return self.returncode


class DebVersionTests(unittest.TestCase):
    def test_a_nightly_sorts_before_its_stable(self):
        self.assertEqual(formats.deb_version('0.2.47'), '0.2.47')
        self.assertEqual(formats.deb_version('0.2.47-nightly.3'), '0.2.47~nightly.3')
        for bad in ('0.2', None):
            with self.assertRaisesRegex(ValueError, 'bad version'):
                formats.deb_version(bad)

    @unittest.skipUnless(shutil.which('dpkg'), 'dpkg')
    def test_dpkg_upgrades_a_nightly_to_its_stable(self):
        def older(first, second):
            return run('dpkg', '--compare-versions', formats.deb_version(first), 'lt', formats.deb_version(second)).returncode == 0
        self.assertTrue(older('0.2.47-nightly.2', '0.2.47-nightly.10'))
        self.assertTrue(older('0.2.47-nightly.10', '0.2.47'))
        self.assertTrue(older('0.2.47', '0.2.48-nightly.1'))


@unittest.skipUnless(shutil.which('readelf') and ELF.is_file(), 'readelf and an ELF executable')
class DebDependsTests(unittest.TestCase):
    def runtime(self, scratch, needed):
        runtime = pathlib.Path(scratch) / 'usr/lib/ardia'
        runtime.mkdir(parents=True)
        shutil.copyfile(ELF, runtime / 'ardia')
        shutil.copyfile(ELF, runtime / 'libqt6_shim.so')
        shutil.copyfile(ELF, runtime / 'libEGL.so')
        self.needed = needed
        return runtime

    def setUp(self):
        self.original = formats.needed_libraries
        formats.needed_libraries = lambda path: self.needed.get(path.name, [])

    def tearDown(self):
        formats.needed_libraries = self.original

    def test_sonames_map_to_packages_once_and_bundled_or_optional_ones_are_skipped(self):
        with tempfile.TemporaryDirectory() as scratch:
            runtime = self.runtime(scratch, {'ardia': ['libc.so.6', 'libnss3.so', 'libsmime3.so', 'libEGL.so', 'libgio-2.0.so.0', 'libglib-2.0.so.0']})
            packages = formats.deb_depends(runtime)
        self.assertRegex(packages[0], r'^libc6 \(>= 2\.[0-9]+\)$')
        self.assertEqual(packages.count('libnss3'), 1)
        self.assertEqual(packages.count('libglib2.0-0t64 | libglib2.0-0'), 1)
        self.assertIn('libgtk-3-0t64 | libgtk-3-0', packages)
        self.assertIn('libsecret-1-0', packages)
        self.assertIn('xdg-utils', packages)
        self.assertIn('curl', packages)
        for gpu in ('libegl1', 'libgl1', 'libgl1-mesa-dri', 'libvulkan1', 'mesa-vulkan-drivers | vulkan-icd'):
            self.assertEqual(packages.count(gpu), 1, gpu)
        self.assertFalse([package for package in packages if 'qt' in package.lower()])

    def test_an_unknown_soname_fails_the_build(self):
        with tempfile.TemporaryDirectory() as scratch:
            runtime = self.runtime(scratch, {'ardia': ['libc.so.6', 'libnew.so.1']})
            with self.assertRaisesRegex(ValueError, 'libnew.so.1'):
                formats.deb_depends(runtime)

    def test_aarch64_glibc_loader_is_recognised(self):
        with tempfile.TemporaryDirectory() as scratch:
            runtime = self.runtime(scratch, {'ardia': ['libc.so.6', 'ld-linux-aarch64.so.1', 'libnss3.so']})
            packages = formats.deb_depends(runtime)
        self.assertIn('libnss3', packages)
        self.assertRegex(packages[0], r'^libc6 \(>= 2\.[0-9]+\)$')


class PkgbuildTests(unittest.TestCase):
    def test_nginx_serves_signed_arch_databases_and_versioned_packages(self):
        nginx = (REPO / 'infra/site/nginx.conf').read_text()
        routes = re.findall(r'location ~ "\^/arch/(.+?)\$" \{(.*?)\n  \}', nginx, re.S)

        def redirect(path):
            for pattern, block in routes:
                match = re.fullmatch(pattern.replace('(?<', '(?P<'), path)
                if match:
                    self.assertIn('add_header Cache-Control "no-store" always;', block)
                    target = re.search(r'return 302 (\S+);', block)[1]
                    return re.sub(r'\$(\w+)', lambda m: match[m[1]], target)

        for channel, repo in [('stable', 'ardia'), ('nightly', 'ardia-nightly')]:
            for suffix in ('', '.sig'):
                for kind in ('db', 'files'):
                    path = f'{channel}/x86_64/{repo}.{kind}{suffix}'
                    self.assertEqual(redirect(path), f'https://raw.githubusercontent.com/ardia-browser/ardia/arch-repo/{path}')
                for version in ('0.2.51', '0.2.51-nightly.12'):
                    package = f'ardia-bin-{version.replace("-nightly", "nightly")}-1-x86_64.pkg.tar.zst{suffix}'
                    target = f'https://github.com/ardia-browser/ardia/releases/download/v{version}/{package}'
                    if channel == 'stable' and 'nightly' in version:
                        target = None
                    self.assertEqual(redirect(f'{channel}/x86_64/{package}'), target)
        for path in ('nightly/x86_64/ardia.db', 'stable/x86_64/ardia-nightly.files', 'stable/aarch64/ardia.db',
                     'stable/x86_64/ardia.db.extra', 'nightly/x86_64/ardia-bin-0.2.51nightly-1-x86_64.pkg.tar.zst'):
            self.assertIsNone(redirect(path), path)

    def test_committed_srcinfo_matches_the_pkgbuild(self):
        result = run(ARCH / 'update-pkgbuild.sh', '--check')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_update_pins_the_release_tarball(self):
        with tempfile.TemporaryDirectory() as scratch:
            result = run(ARCH / 'update-pkgbuild.sh', '0.2.48-nightly.1', '--sha256', DIGEST, '--out', scratch)
            self.assertEqual(result.returncode, 0, result.stderr)
            pkgbuild = (pathlib.Path(scratch) / 'PKGBUILD').read_text()
            srcinfo = (pathlib.Path(scratch) / '.SRCINFO').read_text()
        self.assertIn('pkgver=0.2.48nightly.1\n', pkgbuild)
        self.assertIn('pkgrel=1\n', pkgbuild)
        self.assertIn(f"sha256sums=('{DIGEST}')\n", pkgbuild)
        self.assertIn('\tpkgver = 0.2.48nightly.1\n', srcinfo)
        self.assertIn('\tsource = ardia-bin-0.2.48nightly.1.tar.xz::https://github.com/ardia-browser/ardia/releases/download/'
                      'v0.2.48-nightly.1/Ardia-0.2.48-nightly.1-linux-x64.tar.xz\n', srcinfo)
        self.assertIn(f'\tsha256sums = {DIGEST}\n', srcinfo)
        self.assertNotIn('SKIP', pkgbuild + srcinfo)

    @unittest.skipUnless(shutil.which('makepkg'), 'makepkg')
    def test_srcinfo_is_what_makepkg_prints(self):
        with tempfile.TemporaryDirectory() as scratch:
            run(ARCH / 'update-pkgbuild.sh', '0.2.48', '--sha256', DIGEST, '--out', scratch)
            printed = subprocess.run(['makepkg', '--printsrcinfo'], cwd=scratch, capture_output=True, text=True)
            self.assertEqual(printed.stdout, (pathlib.Path(scratch) / '.SRCINFO').read_text())

    @unittest.skipUnless(shutil.which('vercmp'), 'vercmp')
    def test_pacman_sorts_a_nightly_before_its_stable(self):
        def pkgver(version):
            with tempfile.TemporaryDirectory() as scratch:
                run(ARCH / 'update-pkgbuild.sh', version, '--sha256', DIGEST, '--out', scratch)
                return next(line.split('=', 1)[1] for line in (pathlib.Path(scratch) / 'PKGBUILD').read_text().splitlines() if line.startswith('pkgver='))
        ordered = [pkgver(version) for version in ('0.2.46', '0.2.47-nightly.2', '0.2.47-nightly.10', '0.2.47', '0.2.48-nightly.1')]
        for older, newer in zip(ordered, ordered[1:]):
            self.assertEqual(run('vercmp', older, newer).stdout.strip(), '-1', f'{older} < {newer}')

    def test_publish_refuses_to_move_back_and_orders_nightlies_before_stables(self):
        script = (ARCH / 'publish-aur.sh').read_text()
        order_key = script[script.index('order_key() {'):script.index('\n}\n', script.index('order_key() {')) + 3]
        def newest(*versions):
            keys = ' '.join(f'"$(order_key {version})"' for version in versions)
            result = subprocess.run(['bash', '-c', f'{order_key}printf "%s\\n" {keys} | sort -V | tail -1'], capture_output=True, text=True)
            return result.stdout.strip()
        self.assertEqual(newest('0.2.47nightly.2', '0.2.47'), '0.2.47.1.0')
        self.assertEqual(newest('0.2.47nightly.10', '0.2.47nightly.2'), '0.2.47.0.10')
        self.assertEqual(newest('0.2.48nightly.1', '0.2.47'), '0.2.48.0.1')

    def test_bad_input_is_refused(self):
        self.assertEqual(run(ARCH / 'update-pkgbuild.sh', '0.2', '--sha256', DIGEST).returncode, 1)
        self.assertEqual(run(ARCH / 'update-pkgbuild.sh', '0.2.48', '--sha256', 'SKIP').returncode, 1)
        self.assertEqual(run(ARCH / 'update-pkgbuild.sh', '0.2.48').returncode, 1)
        self.assertEqual(run(ARCH / 'update-pkgbuild.sh', '0.2.48', '--sha256', DIGEST, '--arm64-sha256', 'SKIP').returncode, 1)

    def test_multiarch_pkgbuild_pins_x86_64_and_aarch64(self):
        arm64_digest = 'cd' * 32
        with tempfile.TemporaryDirectory() as scratch:
            result = run(ARCH / 'update-pkgbuild.sh', '0.2.48', '--sha256', DIGEST, '--arm64-sha256', arm64_digest, '--out', scratch)
            self.assertEqual(result.returncode, 0, result.stderr)
            pkgbuild = (pathlib.Path(scratch) / 'PKGBUILD').read_text()
            srcinfo = (pathlib.Path(scratch) / '.SRCINFO').read_text()
            self.assertIn("arch=('x86_64' 'aarch64')\n", pkgbuild)
            self.assertIn(f"sha256sums_x86_64=('{DIGEST}')\n", pkgbuild)
            self.assertIn(f"sha256sums_aarch64=('{arm64_digest}')\n", pkgbuild)
            self.assertIn('\tarch = x86_64\n\tarch = aarch64\n', srcinfo)
            self.assertIn('Ardia-0.2.48-linux-arm64.tar.xz\n', srcinfo)
            self.assertIn(f'\tsha256sums_aarch64 = {arm64_digest}\n', srcinfo)
            if shutil.which('makepkg'):
                printed = subprocess.run(['makepkg', '--printsrcinfo'], cwd=scratch, capture_output=True, text=True)
                self.assertEqual(printed.stdout, srcinfo)


class RpmTests(unittest.TestCase):
    DATE = datetime.datetime(2026, 11, 23, tzinfo=datetime.timezone.utc)

    def test_a_nightly_sorts_before_its_stable(self):
        self.assertEqual(formats.rpm_version('0.2.47'), '0.2.47')
        self.assertEqual(formats.rpm_version('0.2.47-nightly.3'), '0.2.47~nightly.3')
        for bad in ('0.2', None, '0.2.47-nightly'):
            with self.assertRaisesRegex(ValueError, 'bad version'):
                formats.rpm_version(bad)

    @unittest.skipUnless(shutil.which('rpm'), 'rpm')
    def test_rpm_upgrades_a_nightly_to_its_stable(self):
        def older(first, second):
            result = run('rpm', '--eval', f'%{{lua: print(rpm.vercmp("{formats.rpm_version(first)}", "{formats.rpm_version(second)}"))}}')
            return result.stdout.strip() == '-1'
        ordered = ('0.2.46', '0.2.47-nightly.2', '0.2.47-nightly.10', '0.2.47', '0.2.48-nightly.1')
        for first, second in zip(ordered, ordered[1:]):
            self.assertTrue(older(first, second), f'{first} < {second}')

    def test_the_spec_leaves_dependencies_to_rpm_but_never_on_what_it_bundles(self):
        spec = formats.rpm_spec('0.2.47-nightly.3', ['libEGL.so', 'libvulkan.so.1'], pathlib.Path('/tmp/tree'), self.DATE)
        self.assertIn('Version: 0.2.47~nightly.3\nRelease: 1\n', spec)
        self.assertIn('AutoReqProv: yes\n', spec)
        self.assertIn('%global __requires_exclude ^(libEGL\\\\.so|libvulkan\\\\.so\\\\.1)\\\\(\n', spec)
        self.assertIn('%global __requires_exclude_from ^/usr/lib/ardia/(libqt5_shim\\\\.so|libqt6_shim\\\\.so)$\n', spec)
        self.assertIn('%global __provides_exclude_from ^/usr/lib/ardia/.*$\n', spec)
        self.assertIn('%global _build_id_links none\n', spec)
        for name in ('libgtk-3.so.0()(64bit)', 'libsecret-1.so.0()(64bit)', 'libEGL.so.1()(64bit)', 'libGL.so.1()(64bit)', 'xdg-utils',
                     '(curl or curl-minimal)', 'openssl'):
            self.assertIn(f'Requires: {name}\n', spec)
        for name in ('/usr/bin/pkexec', '(Mesa-dri or mesa-dri-drivers)', '(libvulkan_lvp or mesa-vulkan-drivers)'):
            self.assertIn(f'Recommends: {name}\n', spec)
        self.assertNotIn('Requires: libvulkan.so.1()(64bit)\n', spec)
        unbundled = formats.rpm_spec('0.2.47-nightly.3', ['libEGL.so'], pathlib.Path('/tmp/tree'), self.DATE)
        self.assertIn('Requires: libvulkan.so.1()(64bit)\n', unbundled)
        files = spec[spec.index('%files'):spec.index('%changelog')]
        for owned in ('/usr/lib/ardia\n', '/usr/bin/ardia\n', '%dir /usr/share/polkit-1/actions\n', '/usr/share/licenses/ardia\n',
                      '/usr/share/applications/ardia.desktop\n', '/usr/share/applications/ardia-little.desktop\n',
                      '/usr/share/applications/ardia-settings.desktop\n', '/usr/share/applications/ardia-import.desktop\n'):
            self.assertIn(owned, files)
        self.assertIn('%defattr(-,root,root,-)', files)
        for owned in ('%config(noreplace) /etc/yum.repos.d/ardia.repo\n', '%config(noreplace) /etc/zypp/repos.d/ardia.repo\n',
                      '%dir /etc/yum.repos.d\n', '%dir /etc/zypp\n', '%dir /etc/zypp/repos.d\n'):
            self.assertIn(owned, files)
        self.assertIn('* Mon Nov 23 2026 Ardia <hello@ardia.dev> - 0.2.47~nightly.3-1', spec)

    def test_the_scriptlets_set_up_apparmor_and_take_it_away_only_on_removal(self):
        spec = formats.rpm_spec('0.2.48', [], pathlib.Path('/tmp/tree'), self.DATE)
        post = spec[spec.index('%post\n'):spec.index('%postun\n')]
        postun = spec[spec.index('%postun\n'):spec.index('%files\n')]
        self.assertIn('install -m 0644 /usr/share/ardia/apparmor/ardia /etc/apparmor.d/ardia', post)
        self.assertIn('if [ "$1" = 0 ]; then', postun)
        self.assertLess(postun.index('if [ "$1" = 0 ]; then'), postun.index('rm -f /etc/apparmor.d/ardia'))
        self.assertNotIn('#!', spec)

    def test_arm64_rpm_spec_uses_aarch64(self):
        spec = formats.rpm_spec('0.2.48', [], pathlib.Path('/tmp/tree'), self.DATE, cpu='arm64')
        self.assertIn('BuildArch: aarch64\n', spec)

    def test_the_policy_leaves_updates_to_rpm(self):
        policy = (LINUX / 'dev.ardia.linux.policy').read_text()
        kept = formats.without_update_action(policy)
        self.assertNotIn('dev.ardia.linux.update', kept)
        self.assertNotIn('ardia-update', kept)
        self.assertIn('<action id="dev.ardia.linux.reauthenticate">', kept)
        ElementTree.fromstring(kept.split('\n', 2)[2])
        with self.assertRaisesRegex(ValueError, 'no dev.ardia.linux.update action'):
            formats.without_update_action(kept)

    @unittest.skipUnless(shutil.which('rpmbuild') and shutil.which('rpm') and ELF.is_file(), 'rpmbuild')
    def test_a_built_rpm_is_root_owned_with_a_setuid_helper_a_tilde_version_and_runtime_requires(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch) / 'ardia'
            runtime = root / 'lib/ardia'
            runtime.mkdir(parents=True)
            for name in ('ardia', 'libEGL.so', 'chrome-sandbox'):
                shutil.copyfile(ELF, runtime / name)
                (runtime / name).chmod(0o755)
            (runtime / 'ardia-launch').write_text('#!/usr/bin/env bash\n')
            shutil.copyfile(ELF, runtime / formats.APP_LIBRARY_NAME)
            (root / 'share/applications').mkdir(parents=True)
            for name, entry in formats.desktop_entries().items():
                (root / 'share/applications' / name).write_text(entry)
            (root / 'share/icons/hicolor/256x256/apps').mkdir(parents=True)
            (root / 'share/icons/hicolor/256x256/apps/ardia.png').write_bytes(b'png')
            (root / 'share/polkit-1/actions').mkdir(parents=True)
            shutil.copyfile(LINUX / 'dev.ardia.linux.policy', root / 'share/polkit-1/actions/dev.ardia.linux.policy')
            (root / 'share/apparmor.d').mkdir(parents=True)
            shutil.copyfile(LINUX / 'ardia.apparmor', root / 'share/apparmor.d/ardia')
            cpu = 'arm64' if platform.machine() in ('arm64', 'aarch64') else 'x64'
            built = formats.build_rpm(root, pathlib.Path(scratch) / 'ardia.rpm', '0.2.48-nightly.1', 'w1.gzdio', cpu=cpu)
            self.assertEqual(run('rpm', '-qp', '--qf', '%{ARCH}', built).stdout, formats.RPM_ARCH[cpu])
            requires = run('rpm', '-qpR', built).stdout
            listing = run('rpm', '-qplv', built).stdout
            configs = run('rpm', '-qpc', built).stdout
            version = run('rpm', '-qp', '--qf', '%{VERSION}', built).stdout
        self.assertEqual(version, '0.2.48~nightly.1')
        self.assertIn('libsecret-1.so.0()(64bit)', requires)
        self.assertRegex(listing, r'-rwsr-xr-x\s+1 root\s+root .* /usr/lib/ardia/chrome-sandbox\n')
        self.assertRegex(listing, r'/usr/bin/ardia -> \.\./lib/ardia/ardia-launch\n')
        self.assertRegex(listing, r'-rw-r--r--\s+1 root\s+root .* /usr/lib/ardia/package-manager\n')
        self.assertNotRegex(listing, r'(?m)^\S+\s+\d+ (?!root\s+root)')
        for name in formats.desktop_entries():
            self.assertRegex(listing, rf'-rw-r--r--\s+1 root\s+root .* /usr/share/applications/{re.escape(name)}\n')
        for path in formats.RPM_REPO_FILES:
            self.assertRegex(listing, rf'-rw-r--r--\s+1 root\s+root .* {re.escape(path)}\n')
        self.assertEqual(sorted(configs.split()), sorted(formats.RPM_REPO_FILES))


def packaging_version_pattern():
    match = re.search(r"^VERSION_PATTERN = re\.compile\(r'(.+)'\)$", (LINUX / 'package.py').read_text(), re.M)
    return re.compile(match[1])


class RpmRepositoryTests(unittest.TestCase):
    SITE = REPO / 'apps/site/public/rpm'
    NGINX = (REPO / 'infra/site/nginx.conf').read_text()
    RELEASES = 'https://github.com/ardia-browser/ardia/releases'

    def repository(self, name):
        lines = (LINUX / 'rpm' / name).read_text().splitlines()
        self.assertEqual(lines[0], '[ardia]')
        return dict(line.split('=', 1) for line in lines[1:])

    def test_the_repository_files_check_every_signature(self):
        self.assertEqual(sorted(formats.RPM_REPO_FILES.values()), ['ardia-zypper.repo', 'ardia.repo'])
        for name in formats.RPM_REPO_FILES.values():
            repository = self.repository(name)
            self.assertEqual(repository['baseurl'], 'https://ardia.dev/rpm/stable/$basearch/', name)
            self.assertEqual(repository['gpgkey'], 'https://ardia.dev/rpm/ardia.asc', name)
            for option in ('enabled', 'gpgcheck', 'repo_gpgcheck'):
                self.assertEqual(repository[option], '1', f'{name} {option}')

    def test_dnf_never_fails_a_system_update_over_ardia_and_dnf5_knows_every_option(self):
        repository = self.repository('ardia.repo')
        self.assertEqual(repository['skip_if_unavailable'], '1')
        self.assertEqual(sorted(repository), ['baseurl', 'enabled', 'gpgcheck', 'gpgkey', 'name', 'repo_gpgcheck', 'skip_if_unavailable'])

    def test_zypper_refreshes_ardia_on_its_own_and_checks_packages(self):
        repository = self.repository('ardia-zypper.repo')
        self.assertEqual((repository['autorefresh'], repository['pkg_gpgcheck'], repository['type']), ('1', '1', 'rpm-md'))

    def test_the_site_serves_the_packaged_repository_files_and_the_committed_key(self):
        for name in ('ardia.repo', 'ardia-zypper.repo', 'ardia.asc'):
            self.assertEqual((self.SITE / name).read_bytes(), (LINUX / 'rpm' / name).read_bytes(), name)

    @unittest.skipUnless(shutil.which('gpg'), 'gpg')
    def test_every_committed_key_is_an_rsa_4096_signing_key_that_never_expires(self):
        with tempfile.TemporaryDirectory() as home:
            listing = run('gpg', '--homedir', home, '--batch', '--with-colons', '--show-keys', LINUX / 'rpm/ardia.asc').stdout
        keys = [line.split(':') for line in listing.splitlines() if line.startswith('pub:')]
        self.assertGreaterEqual(len(keys), 1)
        for key in keys:
            self.assertEqual((key[2], key[3]), ('4096', '1'))
            self.assertIn('s', key[11])
            self.assertEqual(key[6], '')

    def location(self, pattern):
        match = re.search(r'location ~ "\^' + re.escape(pattern) + r'(.+?)\$" \{(.*?)\n  \}', self.NGINX, re.S)
        self.assertIsNotNone(match, pattern)
        return match[1], match[2]

    def test_nginx_redirects_the_repository_to_the_latest_stable_release(self):
        names, body = self.location('/rpm/stable/repodata/')
        names = re.compile(re.fullmatch(r'\(\?<rpm_repodata>(.+)\)', names)[1])
        for name in ('repomd.xml', 'repomd.xml.asc', f'{DIGEST}-primary.xml.gz', f'{DIGEST}-filelists.xml.gz', f'{DIGEST}-other.xml.gz'):
            self.assertTrue(names.fullmatch(name), name)
        for name in ('', '../x', '.hidden', 'a/b', 'a\r\nSet-Cookie: x', 'a' * 129, 'a%2Fb'):
            self.assertFalse(names.fullmatch(name), name)
        self.assertIn(f'return 302 {self.RELEASES}/latest/download/ardia-rpm-repodata-$rpm_repodata;', body)
        self.assertIn('add_header Cache-Control "no-store" always;', body)
        exact = re.search(r'location = /rpm/stable/repodata/repomd\.xml \{(.*?)\n  \}', self.NGINX, re.S)
        self.assertIsNotNone(exact)
        self.assertIn(f'error_page 404 =302 {self.RELEASES}/latest/download/ardia-rpm-repodata-repomd.xml;', exact[1])
        self.assertIn('mirror /_rpm_repo_check;', exact[1])
        server = (LINUX / 'rpm/test-repo-server.py').read_text()
        self.assertIn(f"NAME = re.compile(r'{names.pattern}')", server)

    def test_nginx_sends_zypper_which_ignores_xml_base_to_the_release_of_the_package(self):
        versions, body = self.location('/rpm/stable/Ardia-')
        grammar = re.fullmatch(r'\(\?<rpm_version>(.+)\)-linux-x64\\\.rpm', versions)[1]
        packaged = packaging_version_pattern()
        self.assertEqual(f'^{grammar}$', packaged.pattern, 'nginx takes the versions package.py builds')
        versions = re.compile(grammar)
        for version in ('0.2.50', '0.2.50-nightly.3', '10.20.300-beta.12', '0.2.12345'):
            self.assertTrue(versions.fullmatch(version), version)
        for version in ('0.2', '0.2.50-Beta.1', '0.2.50-nightly', '../0.2.50', '0.2.50/x', '0.2.50\r\n'):
            self.assertFalse(versions.fullmatch(version), version)
        self.assertIn(f'return 302 {self.RELEASES}/download/v$rpm_version/Ardia-$rpm_version-linux-x64.rpm;', body)

    def test_every_rpm_repository_tool_takes_the_version_grammar_package_py_builds(self):
        grammar = packaging_version_pattern().pattern.removeprefix('^').removesuffix('$')
        for script in ('rpm/test-repo-server.py', 'rpm/repodata.py'):
            self.assertIn(f"VERSION = re.compile(r'{grammar}')", (LINUX / script).read_text(), script)
        self.assertIn(f'[[ "$version" =~ ^{grammar}$ ]]', (LINUX / 'rpm/sign-release.sh').read_text())

    def test_the_repository_check_counts_only_the_client_kind(self):
        check = re.search(r'location = /_rpm_repo_check \{(.*?)\n  \}', self.NGINX, re.S)[1]
        self.assertIn('internal;', check)
        self.assertIn('proxy_pass_request_headers off;', check)
        body = json.loads(re.search(r"proxy_set_body '(.*)';", check)[1].replace('${dollar}', '$'))
        attributes = {item['key']: item['value'] for item in body['resourceLogs'][0]['scopeLogs'][0]['logRecords'][0]['attributes']}
        self.assertEqual(sorted(attributes), ['$lib', 'client', 'distinct_id', 'event', 'timestamp', 'uuid'])
        self.assertEqual(attributes['client'], {'stringValue': '$rpm_repo_client'})
        clients = re.search(r'map \$http_user_agent \$rpm_repo_client \{(.*?)\n\}', self.NGINX, re.S)[1]
        self.assertEqual(sorted(line.split()[-1].rstrip(';') for line in clients.strip().splitlines()), ['dnf', 'other', 'packagekit', 'zypper'])

    @unittest.skipUnless(shutil.which('gpg'), 'gpg')
    def test_a_new_key_is_rsa_4096_and_its_private_half_is_private(self):
        with tempfile.TemporaryDirectory() as scratch:
            folder = pathlib.Path(scratch)
            result = run(LINUX / 'rpm/new-signing-key.sh', '--public', folder / 'a.asc', '--public', folder / 'b.asc', '--private', folder / 'key.asc')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((folder / 'key.asc').stat().st_mode & 0o777, 0o600)
            self.assertIn('BEGIN PGP PRIVATE KEY BLOCK', (folder / 'key.asc').read_text())
            self.assertEqual((folder / 'a.asc').read_bytes(), (folder / 'b.asc').read_bytes())
            self.assertRegex(result.stdout, r'(?m)^fingerprint [0-9A-F]{40}$')
            again = run(LINUX / 'rpm/new-signing-key.sh', '--public', folder / 'c.asc', '--private', folder / 'key.asc')
            self.assertNotEqual(again.returncode, 0)
            self.assertIn('already exists', again.stderr)
            self.assertFalse((folder / 'c.asc').exists())
            same = run(LINUX / 'rpm/new-signing-key.sh', '--public', folder / 'same.asc', '--private', f'{folder}/./same.asc')
            self.assertNotEqual(same.returncode, 0)
            self.assertIn('is both the public and the private', same.stderr)
            self.assertEqual(sorted(path.name for path in folder.iterdir()), ['a.asc', 'b.asc', 'key.asc'])

    @unittest.skipUnless(shutil.which('gpg') and shutil.which('mv'), 'gpg')
    def test_a_failed_public_key_write_puts_every_public_key_back_and_writes_no_private_key(self):
        with tempfile.TemporaryDirectory() as scratch:
            folder = pathlib.Path(scratch)
            shims = folder / 'shims'
            shims.mkdir()
            (shims / 'mv').write_text(f'#!/bin/sh\nn=$(cat "{folder}/count" 2>/dev/null || echo 0)\nn=$((n + 1))\necho "$n" > "{folder}/count"\n'
                                      f'[ "$n" = 2 ] && exit 1\nexec {shutil.which("mv")} "$@"\n')
            (shims / 'mv').chmod(0o755)
            keys = folder / 'keys'
            keys.mkdir()
            (keys / 'first.asc').write_text('the committed key\n')
            result = subprocess.run([str(LINUX / 'rpm/new-signing-key.sh'), '--public', str(keys / 'first.asc'), '--public', str(keys / 'second.asc'),
                                     '--private', str(keys / 'private.asc')], capture_output=True, text=True, timeout=120,
                                    env={**os.environ, 'PATH': f'{shims}:{os.environ["PATH"]}'})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('every public key file is as it was and no private key was written', result.stderr)
            self.assertEqual((folder / 'count').read_text().strip(), '3')
            self.assertEqual((keys / 'first.asc').read_text(), 'the committed key\n')
            self.assertEqual(sorted(path.name for path in keys.iterdir()), ['first.asc'])


class PackageManagerMarkerTests(unittest.TestCase):
    def staged_root(self, scratch, app=True):
        root = pathlib.Path(scratch) / 'ardia'
        runtime = root / 'lib/ardia'
        runtime.mkdir(parents=True)
        if app:
            (runtime / formats.APP_LIBRARY_NAME).write_bytes(b'\x7fELF')
        (root / 'share/applications').mkdir(parents=True)
        for name, entry in formats.desktop_entries().items():
            (root / 'share/applications' / name).write_text(entry)
        (root / 'share/polkit-1/actions').mkdir(parents=True)
        shutil.copyfile(LINUX / 'dev.ardia.linux.policy', root / 'share/polkit-1/actions/dev.ardia.linux.policy')
        (root / 'share/apparmor.d').mkdir(parents=True)
        shutil.copyfile(LINUX / 'ardia.apparmor', root / 'share/apparmor.d/ardia')
        return root

    def test_the_rpm_tree_tells_the_app_rpm_installed_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            tree = pathlib.Path(scratch) / 'tree'
            formats.stage_rpm_tree(self.staged_root(scratch), tree, '0.2.48')
            marker = tree / 'usr/lib/ardia/package-manager'
            self.assertEqual(marker.read_text(), 'rpm\n')
            self.assertEqual(marker.stat().st_mode & 0o777, 0o644)

    def test_an_rpm_tree_without_the_app_fails_instead_of_shipping_unmarked(self):
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaisesRegex(ValueError, 'has no libardia_app.so to mark as installed by rpm'):
                formats.stage_rpm_tree(self.staged_root(scratch, app=False), pathlib.Path(scratch) / 'tree', '0.2.48')

    def test_the_flatpak_build_tells_the_app_flatpak_installed_it_and_fails_without_the_app(self):
        ardia = formats.flatpak_manifest(FlatpakTests.SOURCE)['modules'][1]
        [command] = [line for line in ardia['build-commands'] if formats.PACKAGE_MANAGER_MARKER in line]
        with tempfile.TemporaryDirectory() as scratch:
            app = pathlib.Path(scratch) / 'app'
            local = command.replace('/app/', shlex.quote(str(app)) + '/')
            (app / 'lib/ardia').mkdir(parents=True)
            self.assertNotEqual(subprocess.run(['sh', '-ec', local]).returncode, 0)
            self.assertFalse((app / 'lib/ardia/package-manager').exists())
            (app / 'lib/ardia' / formats.APP_LIBRARY_NAME).write_bytes(b'\x7fELF')
            self.assertEqual(subprocess.run(['sh', '-ec', local]).returncode, 0)
            self.assertEqual((app / 'lib/ardia/package-manager').read_text(), 'flatpak\n')

    def test_only_the_release_bundle_is_marked_and_the_flathub_manifest_is_left_unmarked(self):
        def marker_lines(manifest):
            return [line for line in manifest['modules'][1]['build-commands'] if formats.PACKAGE_MANAGER_MARKER in line]
        self.assertIn(' echo flatpak > ', marker_lines(formats.flatpak_manifest(FlatpakTests.SOURCE))[0])
        self.assertEqual(marker_lines(formats.flatpak_manifest(FlatpakTests.SOURCE, bundle=False)), [])
        with tempfile.TemporaryDirectory() as scratch:
            result = run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2.49', '--sha256', DIGEST, '--out', scratch)
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads((pathlib.Path(scratch) / 'dev.ardia.Ardia.json').read_text())
        self.assertEqual(marker_lines(manifest), [])

    def test_the_arch_package_writes_the_same_marker_the_formats_write(self):
        line = f"""  printf '%s\\n' {formats.package_manager_line('pacman')} > "$pkgdir/usr/lib/ardia/{formats.PACKAGE_MANAGER_MARKER}"\n"""
        self.assertIn(line, (ARCH / 'PKGBUILD').read_text())

    def test_the_app_reads_the_marker_the_packages_write(self):
        reader = (REPO / 'crates/ardia-app/src/linux_update_kind.rs').read_text()
        self.assertIn(f'pub const MARKER_NAME: &str = "{formats.PACKAGE_MANAGER_MARKER}";', reader)
        for manager in formats.PACKAGE_MANAGERS:
            self.assertIn(f'"{manager}" => ', reader)

    def test_only_managers_ardia_packages_for_are_written(self):
        for manager in ('dpkg', '', 'pacman; rm -rf /', None):
            with self.assertRaisesRegex(ValueError, 'no package manager named'):
                formats.package_manager_line(manager)


class FlatpakTests(unittest.TestCase):
    SOURCE = {'url': 'https://github.com/ardia-browser/ardia/releases/download/v0.2.48/Ardia-0.2.48-linux-x64.tar.xz', 'sha256': DIGEST}

    def test_the_manifest_builds_from_the_release_tarball_on_the_chromium_base_app(self):
        manifest = formats.flatpak_manifest(self.SOURCE)
        self.assertEqual(manifest['id'], 'dev.ardia.Ardia')
        self.assertEqual(manifest['base'], 'org.chromium.Chromium.BaseApp')
        self.assertEqual(manifest['base-version'], manifest['runtime-version'])
        self.assertEqual(manifest['command'], 'ardia')
        zypak, ardia = manifest['modules']
        self.assertEqual(zypak['name'], 'zypak')
        self.assertRegex(zypak['sources'][0]['commit'], r'^[0-9a-f]{40}$')
        self.assertEqual(ardia['sources'][0], {'type': 'archive', **self.SOURCE, 'x-checker-data': formats.RELEASE_CHECKER})
        self.assertEqual(formats.flatpak_manifest({'path': '/x.tar.xz', 'sha256': DIGEST})['modules'][1]['sources'][0], {'type': 'archive', 'path': '/x.tar.xz', 'sha256': DIGEST})
        commands = '\n'.join(ardia['build-commands'])
        self.assertIn('ln -s ../lib/ardia/ardia-launch /app/bin/ardia', commands)
        self.assertIn('install -Dm644 cobalt.ini /app/etc/cobalt.ini', commands)
        self.assertIn('/app/share/applications/dev.ardia.Ardia.desktop', commands)
        for window_class, exported in (('ardia-little', 'little'), ('ardia-settings', 'settings'), ('ardia-import', 'import')):
            self.assertIn(f'share/applications/{window_class}.desktop > dev.ardia.Ardia.{exported}.desktop', commands)
            self.assertIn(f'/app/share/applications/dev.ardia.Ardia.{exported}.desktop', commands)
        self.assertIn('/app/share/icons/hicolor/256x256/apps/dev.ardia.Ardia.png', commands)
        self.assertEqual(manifest, json.loads(json.dumps(manifest)))
        for bad in ({'url': self.SOURCE['url']}, {'path': '/x', 'sha256': 'SKIP'}, {'url': 'u', 'path': 'p', 'sha256': DIGEST}):
            with self.assertRaisesRegex(ValueError, 'the Flatpak source'):
                formats.flatpak_manifest(bad)

    def test_the_finish_args_give_a_browser_what_it_needs_and_no_more_of_home_than_import_reads(self):
        args = formats.flatpak_manifest(self.SOURCE)['finish-args']
        for wanted in ('--share=network', '--share=ipc', '--socket=wayland', '--socket=x11', '--socket=pulseaudio', '--device=all',
                       '--filesystem=xdg-download', '--talk-name=org.freedesktop.Notifications', '--talk-name=org.freedesktop.secrets'):
            self.assertIn(wanted, args)
        for arg in args:
            if arg.startswith('--filesystem='):
                grant = arg.split('=', 1)[1]
                self.assertTrue(grant in ('xdg-download', 'xdg-run/pipewire-0') or grant.endswith(':ro'), grant)
                self.assertNotIn(grant.split(':')[0], ('home', 'host', '~', 'xdg-config'))

    def test_every_browser_import_reads_is_granted_read_only(self):
        source = (REPO / 'engine/ardiacore-linux/src/ardia/linux/ac_linux_import_readers.cc').read_text()
        table = source[source.index('kBrowsers[] = {'):source.index('};', source.index('kBrowsers[] = {'))]
        rows = re.findall(r'\{"\w+", "[^"]+", Family::k\w+, (true|false), "([^"]+)", (?:true|false), (true|false), (?:"([^"]+)"|nullptr)', table)
        self.assertGreater(len(rows), 20)
        folders = []
        for under_config, path, xdg_under_config, xdg_path in rows:
            folders.append(('xdg-config/' if under_config == 'true' else '~/') + path)
            if xdg_path:
                folders.append(('xdg-config/' if xdg_under_config == 'true' else '~/') + xdg_path)
        grants = [arg.split('=', 1)[1].removesuffix(':ro') for arg in formats.flatpak_manifest(self.SOURCE)['finish-args'] if arg.endswith(':ro')]
        for folder in folders:
            self.assertTrue(any(folder == grant or folder.startswith(grant + '/') for grant in grants), f'import reads {folder}, which the Flatpak cannot see')

    def test_cobalt_starts_ardias_browser_binary_through_zypak(self):
        ini = formats.COBALT_INI
        self.assertIn('EntryPoint=/app/lib/ardia/ardia\n', ini)
        self.assertIn('WrapperScript=/app/bin/ardia\n', ini)
        self.assertIn('[Zypak]\nEnabled=true\nSandboxFilename=chrome-sandbox\n', ini)

    def test_metainfo_names_the_app_its_desktop_entry_and_the_release(self):
        date = datetime.datetime(2026, 11, 23, tzinfo=datetime.timezone.utc)
        for version, kind in (('0.2.48', 'stable'), ('0.2.48-nightly.2', 'development')):
            component = ElementTree.fromstring(formats.flatpak_metainfo(version, date))
            self.assertEqual(component.findtext('id'), 'dev.ardia.Ardia')
            self.assertEqual(component.find('launchable').text, 'dev.ardia.Ardia.desktop')
            self.assertEqual(component.findtext('project_license'), 'GPL-3.0-only')
            release = component.find('releases/release')
            self.assertEqual((release.get('version'), release.get('date'), release.get('type')), (version, '2026-11-23', kind))

    def test_the_flathub_manifest_points_at_the_published_tarball(self):
        with tempfile.TemporaryDirectory() as scratch:
            result = run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2.48-nightly.1', '--sha256', DIGEST, '--out', scratch)
            self.assertEqual(result.returncode, 0, result.stderr)
            folder = pathlib.Path(scratch)
            manifest = json.loads((folder / 'dev.ardia.Ardia.json').read_text())
            self.assertEqual(sorted(path.name for path in folder.iterdir()), [
                'cobalt.ini', 'dev.ardia.Ardia.json', 'dev.ardia.Ardia.metainfo.xml', 'flathub.json', 'zypak-bus-wait.patch'])
            self.assertEqual(json.loads((folder / 'flathub.json').read_text()), {'only-arches': ['x86_64']})
            images = [image.text for image in ElementTree.parse(folder / 'dev.ardia.Ardia.metainfo.xml').getroot().iter('image')]
        self.assertEqual(manifest['modules'][1]['sources'][0], {
            'type': 'archive', 'sha256': DIGEST,
            'url': 'https://github.com/ardia-browser/ardia/releases/download/v0.2.48-nightly.1/Ardia-0.2.48-nightly.1-linux-x64.tar.xz',
            'x-checker-data': formats.RELEASE_CHECKER})
        self.assertTrue(images and all(image.startswith('https://raw.githubusercontent.com/ardia-browser/ardia/v0.2.48-nightly.1/') for image in images), images)
        with tempfile.TemporaryDirectory() as scratch:
            arm64 = run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2.48', '--sha256', DIGEST, '--cpu', 'arm64', '--out', scratch)
            self.assertEqual(arm64.returncode, 0, arm64.stderr)
            self.assertEqual(json.loads((pathlib.Path(scratch) / 'flathub.json').read_text()), {'only-arches': ['aarch64']})
            arm64_manifest = json.loads((pathlib.Path(scratch) / 'dev.ardia.Ardia.json').read_text())
        self.assertIn('linux-arm64.tar.xz', arm64_manifest['modules'][1]['sources'][0]['x-checker-data']['url-query'])
        self.assertEqual(arm64_manifest['modules'][1]['sources'][0]['url'],
                         'https://github.com/ardia-browser/ardia/releases/download/v0.2.48/Ardia-0.2.48-linux-arm64.tar.xz')
        self.assertNotEqual(run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2', '--sha256', DIGEST, '--out', '/tmp/x').returncode, 0)
        with tempfile.TemporaryDirectory() as scratch:
            commit = 'c' * 40
            result = run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2.49', '--sha256', DIGEST, '--out', scratch, '--screenshots-ref', commit)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(f'/ardia/{commit}/scripts/linux/flathub/screenshots/', (pathlib.Path(scratch) / 'dev.ardia.Ardia.metainfo.xml').read_text())
            for branch in ('main', 'c' * 12, 'v0.2'):
                result = run(sys.executable, LINUX / 'linux_formats.py', 'flathub', '--version', '0.2.49', '--sha256', DIGEST, '--out', scratch, '--screenshots-ref', branch)
                self.assertNotEqual(result.returncode, 0, branch)
                self.assertIn('never a branch', result.stderr)

    def test_the_release_checker_finds_the_stable_tarball_in_the_latest_release(self):
        checker = formats.RELEASE_CHECKER
        self.assertEqual((checker['type'], checker['url'], checker['is-main-source']), ('json', 'https://api.github.com/repos/ardia-browser/ardia/releases/latest', True))
        jq = shutil.which('jq')
        if jq is None:
            self.skipTest('jq')
        release = {'tag_name': 'v0.2.50', 'published_at': '2026-12-03T10:00:00Z', 'assets': [
            {'name': 'Ardia-0.2.50-linux-x64.tar.xz.sha256', 'browser_download_url': 'https://example.invalid/sha'},
            {'name': 'Ardia-0.2.50-linux-x64.tar.xz', 'browser_download_url': 'https://example.invalid/tarball'},
            {'name': 'Ardia-0.2.50-linux-x64.flatpak', 'browser_download_url': 'https://example.invalid/flatpak'}]}
        def query(expression, *extra):
            result = subprocess.run([jq, '-r', *extra, expression], input=json.dumps(release), capture_output=True, text=True, check=True)
            return result.stdout.strip()
        version = query(checker['version-query'])
        self.assertEqual(version, '0.2.50')
        self.assertEqual(query(checker['url-query'], '--arg', 'version', version), 'https://example.invalid/tarball')
        self.assertEqual(query(checker['timestamp-query']), '2026-12-03T10:00:00Z')
        self.assertEqual(formats.ZYPAK['x-checker-data']['type'], 'git')
        self.assertRegex(formats.ZYPAK['tag'], formats.ZYPAK['x-checker-data']['tag-pattern'])

    def test_the_metainfo_meets_flathubs_quality_guidelines(self):
        component = ElementTree.fromstring(formats.flatpak_metainfo('0.2.49', datetime.datetime(2026, 11, 26, tzinfo=datetime.timezone.utc), 'd' * 40))
        summary = component.findtext('summary')
        self.assertLessEqual(len(summary), 35)
        self.assertFalse(summary.endswith('.') or 'Ardia' in summary)
        self.assertEqual({color.get('scheme_preference'): color.text for color in component.iter('color')}, formats.FLATPAK_BRANDING)
        self.assertNotEqual(*formats.FLATPAK_BRANDING.values())
        screenshots = component.findall('screenshots/screenshot')
        self.assertEqual(screenshots[0].get('type'), 'default')
        for screenshot in screenshots:
            caption = screenshot.findtext('caption')
            self.assertTrue(caption and not caption.endswith('.') and not caption[0].isdigit(), caption)
            path = REPO / screenshot.findtext('image').split(f'/ardia/{"d" * 40}/', 1)[1]
            self.assertTrue(path.is_file(), path)
            with path.open('rb') as handle:
                header = handle.read(24)
            self.assertEqual(header[:8], b'\x89PNG\r\n\x1a\n')
            width, height = int.from_bytes(header[16:20], 'big'), int.from_bytes(header[20:24], 'big')
            self.assertTrue(width <= 2000 and height <= 1400, (path, width, height))
        urls = {url.get('type'): url.text for url in component.findall('url')}
        self.assertTrue({'homepage', 'bugtracker', 'vcs-browser', 'donation'} <= set(urls), urls)
        self.assertIsNotNone(component.find("content_rating[@type='oars-1.1']"))
        self.assertEqual(component.find('developer').get('id'), 'dev.ardia')
        self.assertTrue(component.findall('keywords/keyword'))
        self.assertEqual(component.find('recommends/display_length').get('compare'), 'ge')

    def test_release_entries_take_their_linux_lines_from_the_release_notes(self):
        with tempfile.TemporaryDirectory() as scratch:
            notes = pathlib.Path(scratch)
            (notes / '0.3.0.md').write_text('---\ndate: 2026-12-02\nheadline: A Mac joke.\n---\n\n## New\n\n- **Split panes.** Two pages. Thanks, [@a](https://x.invalid).\n'
                                            '- **On Linux, the Flatpak updates**\n  with `flatpak update`. Thanks, [@narasaka](https://x.invalid/1).\n\n## Smaller\n\n'
                                            '- On Linux, Ctrl+Shift+C copies the [address](https://x.invalid). More words here.\n')
            (notes / '0.2.9.md').write_text('---\ndate: 2026-11-30\nheadline: Nothing for Linux.\n---\n\n## Fixed\n\n- **Mac only.** Words.\n')
            (notes / '0.2.10-nightly.1.md').write_text('---\ndate: 2026-12-01\nheadline: A nightly.\n---\n\n- On Linux, a nightly line.\n')
            (notes / '0.3.1.md').write_text('---\ndate: 2026-12-09\nheadline: Later.\n---\n\n- On Linux, from the future.\n')
            (notes / '0.1.0.md').write_text('no front matter\n')
            component = ElementTree.fromstring(formats.flatpak_metainfo('0.3.0', datetime.datetime(2026, 12, 2, tzinfo=datetime.timezone.utc), 'e' * 40, notes))
        releases = component.findall('releases/release')
        self.assertEqual([(release.get('version'), release.get('date'), release.get('type')) for release in releases],
                         [('0.3.0', '2026-12-02', 'stable'), ('0.2.9', '2026-11-30', 'stable')])
        self.assertEqual([item.text for item in releases[0].findall('description/ul/li')],
                         ['On Linux, the Flatpak updates with flatpak update.', 'On Linux, Ctrl+Shift+C copies the address.'])
        self.assertIsNone(releases[1].find('description'))
        self.assertEqual([release.find("url[@type='details']").text for release in releases],
                         ['https://ardia.dev/release-notes#0.3.0', 'https://ardia.dev/release-notes#0.2.9'])

    def test_from_tarball_forwards_screenshots_ref_to_flatpak_metainfo(self):
        commit = 'a' * 40
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            tarball = root / 'Ardia-0.2.49-linux-x64.tar.xz'
            tarball.write_bytes(b'tarball')

            def run_case(output, extra_args):
                captured = []

                def capture_metainfo(command):
                    manifest = pathlib.Path(command[-1])
                    captured.append((manifest.parent / f'{formats.FLATPAK_ID}.metainfo.xml').read_text())

                argv = ['linux_formats.py', 'from-tarball', '--tarball', str(tarball), '--version', '0.2.49', '--flatpak', str(output), *extra_args]
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()), \
                     mock.patch.object(sys, 'argv', argv), \
                     mock.patch.object(formats.shutil, 'which', side_effect=lambda tool: f'/usr/bin/{tool}'), \
                     mock.patch.object(formats.subprocess, 'run', side_effect=lambda command, **_kwargs: subprocess.CompletedProcess(command, 0)), \
                     mock.patch.object(formats.subprocess, 'Popen', side_effect=lambda command, **_kwargs: FakeFlatpakBuilder(command, on_start=capture_metainfo)):
                    formats.main()
                self.assertEqual(len(captured), 1)
                return [image.text for image in ElementTree.fromstring(captured[0]).iter('image')]

            pinned = run_case(root / 'pinned.flatpak', ['--screenshots-ref', commit])
            self.assertTrue(pinned and all(url.startswith(f'https://raw.githubusercontent.com/ardia-browser/ardia/{commit}/') for url in pinned), pinned)
            default = run_case(root / 'default.flatpak', [])
            self.assertTrue(default and all(url.startswith('https://raw.githubusercontent.com/ardia-browser/ardia/v0.2.49/') for url in default), default)
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr), self.assertRaises(SystemExit) as exited:
                with mock.patch.object(sys, 'argv', ['linux_formats.py', 'from-tarball', '--tarball', str(tarball), '--version', '0.2.49', '--flatpak', str(root / 'bad.flatpak'), '--screenshots-ref', 'main']), \
                     mock.patch.object(formats.shutil, 'which', side_effect=lambda tool: f'/usr/bin/{tool}'), \
                     mock.patch.object(formats.subprocess, 'run') as fake_run:
                    formats.main()
            self.assertNotEqual(exited.exception.code, 0)
            self.assertIn('never a branch', stderr.getvalue())
            fake_run.assert_not_called()

    def build_flatpaks(self, root, state, builder, runs=1):
        payload = root / 'payload'
        payload.mkdir(exist_ok=True)
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr), \
             mock.patch.dict(os.environ, {'ARDIA_FLATPAK_STATE_DIR': str(state), 'DBUS_SESSION_BUS_ADDRESS': 'unix:path=/dev/null'}), \
             mock.patch.object(formats.shutil, 'which', side_effect=lambda tool: f'/usr/bin/{tool}'), \
             mock.patch.object(formats.subprocess, 'run', side_effect=lambda command, **_kwargs: subprocess.CompletedProcess(command, 0)), \
             mock.patch.object(formats.subprocess, 'Popen', side_effect=builder):
            try:
                for run_index in range(runs):
                    work = root / f'run-{run_index}'
                    work.mkdir()
                    formats.build_flatpak_from_dir(payload, root / f'{run_index}.flatpak', '0.2.49', work=work)
            finally:
                self.stderr = stderr.getvalue()

    def test_a_shared_state_dir_keeps_the_manifest_path_so_the_build_cache_hits_across_runs(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            state = root / 'state'
            builds = []

            def record(command):
                manifest = pathlib.Path(command[-1])
                builds.append((command, manifest, json.loads(manifest.read_text())))

            self.build_flatpaks(root, state, lambda command, **_kwargs: FakeFlatpakBuilder(
                command, 'Cache hit for zypak, skipping build\nBuilding module ardia in /x\n', on_start=record), runs=2)

            (first_command, first_manifest, first_json), (_, second_manifest, second_json) = builds
            self.assertEqual(first_manifest, second_manifest)
            self.assertEqual(first_manifest.parent, state / 'manifest')
            self.assertEqual(first_json['modules'][0], second_json['modules'][0])
            self.assertIn(f'--state-dir={state}', first_command)
            self.assertIn('--rebuild-on-sdk-change', first_command)
            self.assertIn('flatpak-builder: Cache hit for zypak, skipping build', self.stderr)
            self.assertIn('flatpak-builder: Building module ardia in /x', self.stderr)

    def test_flatpak_builder_holds_the_state_dir_lock_until_it_exits(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            state = root / 'state'
            contended = []

            def try_lock(_command):
                with open(state / '.manifest.lock') as other:
                    try:
                        fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        contended.append(False)
                    except BlockingIOError:
                        contended.append(True)

            self.build_flatpaks(root, state, lambda command, **_kwargs: FakeFlatpakBuilder(command, on_start=try_lock))
            self.assertEqual(contended, [True])
            with open(state / '.manifest.lock') as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_a_failed_flatpak_builder_keeps_its_whole_output_and_releases_the_lock(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            state = root / 'state'
            output = 'Building module zypak in /x\nmake: *** [Makefile:12: zypak-helper] Error 1\n'
            with self.assertRaises(subprocess.CalledProcessError) as failed:
                self.build_flatpaks(root, state, lambda command, **_kwargs: FakeFlatpakBuilder(command, output, returncode=2))
            self.assertEqual(failed.exception.returncode, 2)
            self.assertEqual(failed.exception.output, output)
            self.assertIn('flatpak-builder: Building module zypak in /x', self.stderr)
            self.assertIn('make: *** [Makefile:12: zypak-helper] Error 1', self.stderr)
            self.assertNotIn('flatpak-builder: done', self.stderr)
            with open(state / '.manifest.lock') as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_an_interrupted_flatpak_builder_tree_is_stopped_before_the_lock_is_released_even_on_a_second_interrupt(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            state = root / 'state'
            builders = []
            signals = []
            polls = iter([None, KeyboardInterrupt, None, -15])
            lock_held_when_stopped = []

            class InterruptedOutput(io.StringIO):
                def __iter__(self):
                    yield 'Building module zypak in /x\n'
                    raise KeyboardInterrupt

            def start(command, **_kwargs):
                builder = FakeFlatpakBuilder(command, stdout=InterruptedOutput())

                def poll():
                    result = next(polls)
                    if result is KeyboardInterrupt:
                        raise KeyboardInterrupt
                    if result is not None:
                        with open(state / '.manifest.lock') as other:
                            try:
                                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
                                lock_held_when_stopped.append(False)
                            except BlockingIOError:
                                lock_held_when_stopped.append(True)
                        builder.returncode = result
                    return result

                builder.poll = poll
                builders.append(builder)
                return builder

            with self.assertRaises(KeyboardInterrupt), \
                 mock.patch.object(formats, 'process_tree', side_effect=lambda pid: [pid, pid + 1]), \
                 mock.patch.object(formats, 'process_running', return_value=False), \
                 mock.patch.object(formats.os, 'kill', side_effect=lambda pid, number: signals.append((pid, number))):
                self.build_flatpaks(root, state, start)
            builder, = builders
            self.assertEqual(builder.returncode, -15)
            self.assertEqual(signals, [(424242, signal.SIGTERM), (424243, signal.SIGTERM)] * 2)
            self.assertTrue(builder.stdout.closed)
            self.assertEqual(lock_held_when_stopped, [True])
            self.assertIn('flatpak-builder: Building module zypak in /x', self.stderr)
            self.assertIn('\nBuilding module zypak in /x\n', self.stderr)
            with open(state / '.manifest.lock') as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)

    @unittest.skipUnless(pathlib.Path('/proc/self/stat').exists(), 'needs /proc')
    def test_stopping_a_wrapped_builder_stops_the_child_its_wrapper_does_not_signal(self):
        wrapper = subprocess.Popen(['sh', '-c', 'sleep 60 & echo $!; wait'], stdout=subprocess.PIPE, text=True)
        child = int(wrapper.stdout.readline())
        try:
            formats.stop_flatpak_builder(wrapper, timeout=5)
            self.assertIsNotNone(wrapper.returncode)
            self.assertFalse(formats.process_running(child))
        finally:
            wrapper.stdout.close()
            with contextlib.suppress(ProcessLookupError):
                os.kill(child, signal.SIGKILL)

    @unittest.skipUnless(shutil.which('appstreamcli'), 'appstreamcli')
    def test_appstreamcli_accepts_the_metainfo(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = pathlib.Path(scratch) / 'dev.ardia.Ardia.metainfo.xml'
            path.write_text(formats.flatpak_metainfo('0.2.49', datetime.datetime(2026, 11, 26, tzinfo=datetime.timezone.utc), 'f' * 40))
            result = run('appstreamcli', 'validate', '--no-net', '--pedantic', path)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == '__main__':
    unittest.main()
