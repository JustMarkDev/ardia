import hashlib
import json
import os
import pathlib
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import unittest

HERE = pathlib.Path(__file__).resolve().parent
HOST_TOOLS = ('awk', 'bash', 'cat', 'chmod', 'dirname', 'find', 'mkdir', 'mktemp', 'openssl', 'realpath', 'rm', 'sleep')
CONTAINER_ENGINE = '''#!{bash}
set -u
case "$1" in
  pull|network|rm|logs) exit 0 ;;
  run) shift ;;
  *) exit 64 ;;
esac
declare -A mounts=()
work_dir=""
while [ $# -gt 0 ]; do
  case "$1" in
    -e)
      if [ "$2" = KEEP_APT_ARCHIVES=1 ]; then keep_archives=1; fi
      if [[ "$2" == CHECK=* ]]; then
        bash -n -c "${{2#CHECK=}}" || exit 2
        echo CHECK >> "$SCRIPTS_SEEN"
      fi
      shift 2 ;;
    -v)
      spec=$2
      host=${{spec%%:*}}
      rest=${{spec#*:}}
      guest=${{rest%%:*}}
      mounts[$guest]=$host
      if [ "$guest" = /install-test-deps.sh ]; then bash -n "$host" || exit 2; fi
      [ -z "${{MOUNTS_SEEN:-}}" ] || echo "$guest" >> "$MOUNTS_SEEN"
      if [ "$guest" = /work ]; then work_dir=$host; fi
      shift 2 ;;
    --name|--network|--network-alias) shift 2 ;;
    -d|--rm) shift ;;
    bash)
      if [ "$2" = -c ]; then
        bash -n -c "$3" || exit 2
        if [ -n "${{mounts[/pkg/ardia.deb]:-}}" ]; then
          if [ -n "${{mounts[/var/cache/apt/archives]:-}}" ]; then [ "${{keep_archives:-}}" = 1 ] || exit 64; fi
          echo "${{mounts[/var/cache/apt/archives]:-}}" > "$HOME/$image.cache"
          printf '%s' "$3" > "$HOME/$image.check"
        fi
        echo bash -c >> "$SCRIPTS_SEEN"
        if [ -n "$work_dir" ] && [[ "$3" == *test-repo-build.sh* ]]; then
          mkdir -p "$work_dir/served/good/v1.0.0" "$work_dir/served/older" "$work_dir/served/keys"
          printf '1.0.0\n' > "$work_dir/served/good/latest"
          : > "$work_dir/served/good/v1.0.0/Ardia-1.0.0-linux-x64.rpm"
          : > "$work_dir/served/older/Ardia-0.9.9-linux-x64.rpm"
          : > "$work_dir/served/ardia.asc"
          : > "$work_dir/served/keys/foreign.asc"
          if [ -n "${{mounts[/scripts]:-}}" ]; then
            bash -n "${{mounts[/scripts]}}/rpm/test-repo-build.sh" || exit 2
            echo test-repo-build.sh >> "$SCRIPTS_SEEN"
          fi
        fi
        exit 0
      fi
      host_script=${{mounts[$2]:-}}
      [ -n "$host_script" ] || exit 64
      bash -n "$host_script" || exit 2
      echo "bash $2" >> "$SCRIPTS_SEEN"
      exit 0 ;;
    python3)
      echo python3 >> "$SCRIPTS_SEEN"
      exit 0 ;;
    *) image=$1; shift ;;
  esac
done
exit 64
'''
SCRIPTS = {
    'deb-install-test.sh': ('ardia.deb', ['bash -c'] * 2),
    'rpm-install-test.sh': ('ardia.rpm', ['bash -c'] * 2 + ['test-repo-build.sh'] + ['python3', 'bash /install-check.sh'] * 3),
    'flatpak-install-test.sh': ('ardia.flatpak', ['CHECK', 'bash -c'] * 2),
}


def run_with_stub_engine(script, package, root, repo=False, **env):
    tools = root / 'bin'
    tools.mkdir()
    for name in HOST_TOOLS:
        (tools / name).symlink_to(shutil.which(name))
    engine = tools / 'docker'
    engine.write_text(CONTAINER_ENGINE.format(bash=shutil.which('bash')))
    engine.chmod(0o755)
    if repo:
        (root / package / 'objects').mkdir(parents=True)
        (root / package / 'refs/heads/app/dev.ardia.Ardia/x86_64').mkdir(parents=True)
        (root / package / 'refs/heads/app/dev.ardia.Ardia/x86_64/stable').write_text('0' * 64 + '\n')
        (root / package / 'config').write_text('[core]\nmode=archive-z2\n')
    else:
        (root / package).write_bytes(b'stand-in')
    seen = root / 'seen'
    seen.write_text('')
    mounts = root / 'mounts'
    mounts.write_text('')
    result = subprocess.run(
        ['/usr/bin/env', 'bash', str(script), str(root / package)],
        cwd=root,
        env={'PATH': str(tools), 'HOME': str(root), 'SCRIPTS_SEEN': str(seen), 'MOUNTS_SEEN': str(mounts), **env},
        capture_output=True,
        text=True,
        timeout=60,
    )
    return result, seen.read_text().split('\n')[:-1], mounts.read_text().split('\n')[:-1]


MISSING_TOOLS = [name for name in HOST_TOOLS if shutil.which(name) is None]
TOOLS_REQUIRED = os.environ.get('ARDIA_REQUIRE_HOST_TOOLS') == '1'


@unittest.skipIf(MISSING_TOOLS and not TOOLS_REQUIRED, f'no {", ".join(MISSING_TOOLS)} on this host')
class InstallTestScriptTests(unittest.TestCase):
    def setUp(self):
        self.assertEqual(MISSING_TOOLS, [], 'ARDIA_REQUIRE_HOST_TOOLS=1 but the host lacks these tools')

    def test_dnf_cache_only_install_and_mirror_fallback(self):
        command = '''
source "$1" rpm
dnf() {
  echo "$*" >> calls
  if [ "$1" = --cacheonly ]; then return "$offline"; fi
  return "$online"
}
install findutils
install which
'''
        for hit, offline, online, modes in (
            ('true', 0, 1, ['--cacheonly', '--cacheonly']),
            ('true', 1, 0, ['--cacheonly', '--refresh', 'online']),
            ('true', 1, 42, ['--cacheonly', '--refresh']),
            ('false', 1, 0, ['online', 'online']),
        ):
            with self.subTest(hit=hit, offline=offline, online=online), tempfile.TemporaryDirectory() as scratch:
                env = dict(PATH=scratch, ARDIA_TOOLS_READY='1', ARDIA_DNF_CACHE_HIT=hit, offline=str(offline), online=str(online))
                result = subprocess.run([shutil.which('bash'), '-c', command, 'test', HERE / 'install-test-deps.sh'],
                                        cwd=scratch, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 42 if online == 42 else 0, result.stderr)
                calls = (pathlib.Path(scratch) / 'calls').read_text().splitlines()
                self.assertEqual([next((arg for arg in line.split() if arg in ('--cacheonly', '--refresh')), 'online')
                                  for line in calls], modes)
                for line in calls:
                    self.assertIn('--setopt=tsflags=nodocs', line)
                    self.assertIn('--setopt=keepcache=True', line)
                    self.assertIn('--setopt=install_weak_deps=False', line)
                    self.assertIn('--setopt=max_parallel_downloads=20', line)
                    self.assertIn('--setopt=timeout=10', line)
                    self.assertIn('--setopt=minrate=16384', line)
                    self.assertTrue(line.endswith((' install findutils', ' install which')))

    def test_dnf5_keeps_fedora_download_settings(self):
        with tempfile.TemporaryDirectory() as scratch:
            command = """
source "$1" rpm
dnf5() { :; }
dnf() { echo "$*"; }
install 'libgtk-3.so.0()(64bit)' '(curl or curl-minimal)'
"""
            result = subprocess.run([shutil.which('bash'), '-c', command, 'test', HERE / 'install-test-deps.sh'],
                                    env=dict(PATH=scratch, ARDIA_TOOLS_READY='1'), capture_output=True, text=True, check=True)
            self.assertIn('--setopt=max_parallel_downloads=10', result.stdout)
            self.assertNotIn('--setopt=timeout=', result.stdout)
            self.assertNotIn('--setopt=minrate=', result.stdout)
            self.assertIn('install libgtk-3.so.0()(64bit) (curl or curl-minimal)', result.stdout)

    def test_every_script_the_install_tests_run_in_a_container_parses(self):
        for name, (package, expected) in SCRIPTS.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                result, seen, mounts = run_with_stub_engine(HERE / name, package, pathlib.Path(scratch))
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(sorted(seen), sorted(expected), result.stdout + result.stderr)
                if name == 'deb-install-test.sh':
                    self.assertNotIn('/var/cache/apt/archives', mounts)
                else:
                    self.assertIn('/install-test-deps.sh', mounts)

    def test_deb_apt_archives_are_kept_separately_for_each_image(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            cache = root / 'apt archives'
            result, _, _ = run_with_stub_engine(HERE / 'deb-install-test.sh', 'ardia.deb', root, ARDIA_DEB_APT_CACHE_DIR=str(cache))
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for image in ('debian:13', 'ubuntu:24.04'):
                archives = cache / image.replace(':', '-')
                self.assertEqual((root / f'{image}.cache').read_text().strip(), str(archives.resolve()))
                self.assertTrue(archives.is_dir())
                check = (root / f'{image}.check').read_text()
                setup, install = check.split('apt-get update -qq')
                self.assertIn('force-unsafe-io > /etc/dpkg/dpkg.cfg.d/99-unsafe-io', setup)
                self.assertIn('rm -f /etc/apt/apt.conf.d/docker-clean', setup)
                self.assertIn('APT::Keep-Downloaded-Packages "true";', setup.splitlines())
                self.assertIn('Binary::apt::APT::Keep-Downloaded-Packages "true";', setup.splitlines())
                self.assertLess(install.index('apt-get satisfy'), install.index('snapshot >/tmp/before'))
                self.assertIn('diff -u /tmp/before /tmp/after', install)

    @unittest.skipIf([name for name in ('sha256sum', 'timeout') if shutil.which(name) is None] and not TOOLS_REQUIRED,
                     'needs sha256sum and timeout')
    def test_release_runs_both_install_checks_alongside_bundling_and_requires_all_three(self):
        for failure in ('none', 'ubuntu', 'fedora', 'bundle', 'empty'):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                (root / 'repo').mkdir()
                scripts = root / 'scripts/linux'
                scripts.mkdir(parents=True)
                install = scripts / 'flatpak-install-test.sh'
                install.write_text('''#!/usr/bin/env bash
set -eu
case "$*" in
  "--drm --cpu x64 repo ubuntu:24.04") distro=ubuntu ;;
  "--cpu x64 repo fedora:43") distro=fedora ;;
  *) echo "unexpected arguments: $*" >&2; exit 64 ;;
esac
echo "$distro start"
echo "$ARDIA_PREFETCHED_IMAGES" > "$distro.started"
read -r -t 5 signal <> "$distro.pipe"
echo "$distro $signal" >&2
if [ "$distro" = fedora ]; then echo done > fedora.finished; fi
[ "$FAIL" != "$distro" ]
''')
                install.chmod(0o755)
                for distro in ('ubuntu', 'fedora'):
                    os.mkfifo(root / f'{distro}.pipe')
                (scripts / 'linux_formats.py').write_text('''
import os, pathlib, signal, sys, time
signal.alarm(5)
assert sys.argv[1:-1] == ['bundle-flatpak', '--cpu', 'x64', '--repo', 'repo', '--destination']
while not all(pathlib.Path(d + '.started').exists() for d in ('ubuntu', 'fedora')):
    time.sleep(0.01)
pathlib.Path('fedora.pipe').write_text('finished\\n')
while not pathlib.Path('fedora.finished').exists():
    time.sleep(0.01)
pathlib.Path('ubuntu.pipe').write_text('finished\\n')
pathlib.Path(sys.argv[-1]).write_bytes(b'' if os.environ['FAIL'] == 'empty' else b'bundle')
sys.exit(int(os.environ['FAIL'] == 'bundle'))
''')
                package = root / 'Ardia-0.3.0-linux-x64.flatpak'
                checksum = root / (package.name + '.sha256')
                checksum.write_text('stale')
                env = dict(os.environ, CPU='x64', VERSION='0.3.0', GITHUB_RUN_ID='42', GITHUB_STEP_SUMMARY=str(root / 'summary'),
                           FAIL=failure, ARDIA_PREFETCHED_IMAGES='ubuntu:24.04 fedora:43')
                result = subprocess.run([HERE / 'bundle-release.sh', 'repo', '.'], cwd=root, env=env,
                                        capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(result.stdout.splitlines()[:4], ['ubuntu start', 'ubuntu finished', 'fedora start', 'fedora finished'])
                for distro in ('ubuntu', 'fedora'):
                    self.assertEqual((root / f'{distro}.started').read_text().strip(), env['ARDIA_PREFETCHED_IMAGES'])
                provenance = (root / 'flatpak-provenance.txt').read_text()
                if failure == 'none':
                    digest = hashlib.sha256(package.read_bytes()).hexdigest()
                    self.assertEqual(checksum.read_text(), f'{digest}  {package.name}\n')
                    self.assertEqual(provenance, 'flatpak ' + checksum.read_text())
                    self.assertFalse((root / 'summary').exists())
                else:
                    reason = ('flatpak build-bundle failed' if failure in ('bundle', 'empty')
                              else 'it failed scripts/linux/flatpak-install-test.sh')
                    self.assertFalse(package.exists())
                    self.assertFalse(checksum.exists())
                    self.assertEqual(provenance, f'flatpak dropped: {reason} in run 42\n')
                    self.assertIn(f'::error::{reason} in run 42', result.stdout)
                    self.assertIn(f'({reason} in run 42)', (root / 'summary').read_text())

    @unittest.skipUnless(shutil.which('flatpak'), 'needs flatpak')
    def test_release_bundles_the_exported_flatpak_and_writes_its_checksum(self):
        for cpu, arch in (('x64', 'x86_64'), ('arm64', 'aarch64')):
            with self.subTest(cpu), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                build = root / 'build'
                (build / 'files').mkdir(parents=True)
                (build / 'export').mkdir()
                (build / 'metadata').write_text(f'[Application]\nname=dev.ardia.Ardia\nruntime=org.freedesktop.Platform/{arch}/25.08\n')
                repo = root / 'repo'
                subprocess.run(['flatpak', 'build-export', f'--arch={arch}', repo, build, 'stable'], check=True, stdout=subprocess.DEVNULL)
                scripts = root / 'scripts/linux'
                scripts.mkdir(parents=True)
                (scripts / 'linux_formats.py').symlink_to(HERE / 'linux_formats.py')
                (scripts / 'flatpak-install-test.sh').symlink_to('/usr/bin/true')
                env = dict(os.environ, CPU=cpu, VERSION='0.3.0', GITHUB_RUN_ID='42', GITHUB_STEP_SUMMARY=str(root / 'summary'))
                subprocess.run([HERE / 'bundle-release.sh', repo, root], cwd=root, env=env, check=True, timeout=30)
                package = root / f'Ardia-0.3.0-linux-{cpu}.flatpak'
                self.assertGreater(package.stat().st_size, 0)
                subprocess.run(['sha256sum', '--check', package.name + '.sha256'], cwd=root, check=True)
                self.assertEqual((root / 'flatpak-provenance.txt').read_text(), 'flatpak ' + (root / (package.name + '.sha256')).read_text())
                if cpu == 'x64':
                    (scripts / 'flatpak-install-test.sh').unlink()
                    (scripts / 'flatpak-install-test.sh').symlink_to('/usr/bin/false')
                    subprocess.run([HERE / 'bundle-release.sh', repo, root], cwd=root, env=env, check=True, capture_output=True, timeout=30)
                    self.assertFalse(package.exists())
                    self.assertFalse((root / (package.name + '.sha256')).exists())
                    self.assertIn('flatpak dropped: it failed scripts/linux/flatpak-install-test.sh', (root / 'flatpak-provenance.txt').read_text())

    def test_the_flatpak_test_initializes_the_system_repo_for_fedora(self):
        script = (HERE / 'flatpak-install-test.sh').read_text()
        self.assertIn('flatpak remote-add --system --if-not-exists flathub', script)

    def test_the_flatpak_test_installs_a_bundle_or_an_exported_repo(self):
        for package, repo, guest, absent in (('ardia.flatpak', False, '/pkg/ardia.flatpak', '/pkg/ardia-repo'),
                                             ('flatpak-repo', True, '/pkg/ardia-repo', '/pkg/ardia.flatpak')):
            with self.subTest(package), tempfile.TemporaryDirectory() as scratch:
                result, _, mounts = run_with_stub_engine(HERE / 'flatpak-install-test.sh', package, pathlib.Path(scratch), repo=repo)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn(guest, mounts)
                self.assertNotIn(absent, mounts)

    def test_the_flatpak_test_refuses_a_folder_without_the_stable_app_ref(self):
        with tempfile.TemporaryDirectory() as scratch:
            empty = pathlib.Path(scratch) / 'empty'
            empty.mkdir()
            no_stable = pathlib.Path(scratch) / 'no-stable'
            (no_stable / 'objects').mkdir(parents=True)
            (no_stable / 'refs/heads/app/dev.ardia.Ardia/x86_64').mkdir(parents=True)
            (no_stable / 'config').write_text('[core]\nmode=archive-z2\n')
            for folder in (empty, no_stable):
                with self.subTest(folder.name):
                    result = subprocess.run(['bash', str(HERE / 'flatpak-install-test.sh'), str(folder)], capture_output=True, text=True, timeout=60)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn('is not an OSTree repository with app/dev.ardia.Ardia/x86_64/stable', result.stderr)

    def test_the_stub_engine_rejects_a_stray_brace_in_a_container_script(self):
        for name, (package, _) in SCRIPTS.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                broken = root / name
                shutil.copy2(HERE / 'widevine-check.html', root / 'widevine-check.html')
                shutil.copy2(HERE / 'install-test-deps.sh', root / 'install-test-deps.sh')
                text = (HERE / name).read_text()
                if "\ncheck='\n" in text:
                    broken.write_text(text.replace("\ncheck='\n", "\ncheck='\n}\n", 1))
                else:
                    shutil.copytree(HERE / 'rpm', root / 'rpm')
                    broken.write_text(text)
                    check_file = root / 'rpm/install-check.sh'
                    check_file.write_text(check_file.read_text().replace('set -euo pipefail\n', 'set -euo pipefail\n}\n', 1))
                result, _, _ = run_with_stub_engine(broken, package, root)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("syntax error near unexpected token `}'", result.stdout + result.stderr)

    def test_flatpak_control_driver_retries_transient_startup_timeouts(self):
        script = (HERE / 'flatpak-install-test.sh').read_text()
        match = re.search(r'cat >"\$box/control\.py" <<"PY"\n(.*?)\nPY\n', script, re.S)
        self.assertIsNotNone(match)
        control_source = match.group(1).replace('\'"\'"\'', "'")
        with tempfile.TemporaryDirectory() as scratch:
            box = pathlib.Path(scratch)
            control = box / 'control.py'
            control.write_text(control_source)
            sock_path = box / 'ArdiaControl.sock'
            server = socket.socket(socket.AF_UNIX)
            server.bind(str(sock_path))
            server.listen(1)
            seen = []

            def serve():
                conn, _ = server.accept()
                with conn, conn.makefile('r') as reader:
                    counts = {'hello': 0, 'status': 0}
                    for line in reader:
                        req = json.loads(line)
                        method = req['method']
                        seen.append(method)
                        if method in counts:
                            counts[method] += 1
                            if counts[method] == 1:
                                reply = {'id': req['id'], 'error': {'code': 'failed', 'message': "Ardia didn't answer in time; the request may still run."}}
                            elif method == 'hello':
                                reply = {'id': req['id'], 'result': {'app': 'Ardia', 'version': '0.2.51', 'protocol': 4}}
                            else:
                                reply = {'id': req['id'], 'result': {'started': True, 'windows': 1}}
                        elif method == 'new_tab':
                            reply = {'id': req['id'], 'result': {'tab': 'tab-1'}}
                        elif method == 'list_tabs':
                            tabs = [
                                {'id': 'tab-1', 'url': 'file://' + str(box / 'page.html'), 'title': 'ardia', 'loading': False},
                                {'id': 'tab-2', 'url': 'file://' + str(box / 'second.html'), 'title': 'second', 'loading': False},
                            ]
                            reply = {'id': req['id'], 'result': tabs}
                        elif method == 'quit':
                            reply = {'id': req['id'], 'result': {'quitting': True}}
                        else:
                            reply = {'id': req['id'], 'result': {}}
                        conn.sendall((json.dumps(reply) + '\n').encode())
                        if method == 'quit':
                            break
                server.close()

            worker = threading.Thread(target=serve, daemon=True)
            worker.start()
            (box / 'second').write_text('')
            (box / 'quit').write_text('')
            result = subprocess.run(['python3', str(control), str(box), str(sock_path)], capture_output=True, text=True, timeout=30)
            worker.join(timeout=5)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr + (box / 'failed').read_text() if (box / 'failed').exists() else result.stdout + result.stderr)
            self.assertEqual(seen.count('hello'), 2)
            self.assertEqual(seen.count('status'), 2)
            self.assertTrue((box / 'loaded').exists())
            self.assertTrue((box / 'quitting').exists())


if __name__ == '__main__':
    unittest.main()
