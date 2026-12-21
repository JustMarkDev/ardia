#!/usr/bin/env python3
import fnmatch
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import textwrap
import unittest

REPO = pathlib.Path(__file__).resolve().parents[2]
MANIFESTS = ('Cargo.toml', 'packages/core-rs/Cargo.toml')
BINARIES = ('ardia-app-host',)


def linux_pull_request_paths():
    lines = (REPO / '.github/workflows/linux.yml').read_text().splitlines()
    start = lines.index('    paths: &linux') + 1
    paths = []
    for line in lines[start:]:
        stripped = line.strip()
        if not stripped.startswith('- '):
            break
        paths.append(stripped[2:].strip('"'))
    return paths


def in_tree_crates(names):
    packages = {}
    for manifest in MANIFESTS:
        listed = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--no-deps', '--manifest-path', str(REPO / manifest)],
                                check=True, capture_output=True, text=True)
        for package in json.loads(listed.stdout)['packages']:
            packages[package['name']] = package
    seen = set()
    pending = list(names)
    while pending:
        name = pending.pop()
        if name in seen or name not in packages:
            continue
        seen.add(name)
        pending.extend(dep['name'] for dep in packages[name]['dependencies'] if dep.get('path'))
    return sorted(pathlib.Path(packages[name]['manifest_path']).parent.relative_to(REPO).as_posix() for name in seen)


class LinuxWorkflowPathTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which('ostree'), 'needs ostree')
    def test_flatpak_cache_keeps_the_zypak_checkout_and_drops_browser_objects(self):
        with tempfile.TemporaryDirectory() as scratch:
            home = pathlib.Path(scratch)
            state = home / '.cache/ardia-flatpak-state'
            flatpak = home / '.local/share/flatpak'
            tree = home / 'tree'
            disposable = [state / name for name in ('rofiles', 'downloads', 'ccache', 'manifest')] + [flatpak / 'repo/tmp/staging']
            keep = [state / 'git', state / 'checksums', flatpak / 'runtime', flatpak / 'app']
            for directory in disposable + keep + [tree]:
                directory.mkdir(parents=True)
                (directory / 'data').write_text('cached')

            def ostree(*args):
                return subprocess.check_output(['ostree', f'--repo={state / "cache"}', *args], stderr=subprocess.PIPE, text=True).strip()

            ostree('init', '--mode=bare-user-only')
            branch = 'aarch64-dev.ardia.Ardia.json'
            commits = {}
            for stage in ('init', 'build-zypak', 'build-ardia', 'cleanup', 'finish', 'screenshots'):
                (tree / stage).write_text(stage)
                commits[stage] = ostree('commit', f'--branch={branch}/{stage}', f'--subject={stage}', f'--tree=dir={tree}')
            browser = ostree('ls', '-C', f'{branch}/build-ardia', '/build-ardia').split()[-2]
            ostree('show', browser)
            env = dict(os.environ, HOME=scratch, GITHUB_ACTIONS='true')
            subprocess.run([REPO / 'scripts/linux/prune-flatpak-cache.sh'], env=env, check=True)
            self.assertEqual(set(ostree('refs').splitlines()), {f'{branch}/init', f'{branch}/build-zypak'})
            for stage in ('init', 'build-zypak'):
                self.assertEqual(ostree('rev-parse', f'{branch}/{stage}'), commits[stage])
            self.assertEqual(ostree('cat', f'{branch}/build-zypak', '/build-zypak'), 'build-zypak')
            for obj in (browser, commits['build-ardia']):
                with self.assertRaises(subprocess.CalledProcessError):
                    ostree('show', obj)
            ostree('fsck')
            for directory in keep:
                self.assertEqual((directory / 'data').read_text(), 'cached')
            for directory in disposable:
                self.assertFalse(directory.exists())

    def test_linux_source_pack_contains_only_materialized_blobs_and_cannot_replace_the_pr_index(self):
        job = (REPO / '.github/workflows/gpui.yml').read_text().split('\n  linux:\n', 1)[1].split('\n  linux-test:', 1)[0]
        writer = job.split('name: Cache checked-out source blobs', 1)[1].split('\n      - ', 1)[0]
        self.assertIn("if: github.event_name == 'push' && github.ref == 'refs/heads/main'", writer)
        self.assertIn('git index-pack --stdin <"$pack"', job)
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)

            def git(*args, **kwargs):
                return subprocess.check_output(['git', *args], cwd=root, **kwargs).strip()

            git('init', '-q')
            for name in ('crates', 'other'):
                (root / name).mkdir()
                (root / name / 'lib.rs').write_text(name)
            git('add', '.')
            git('-c', 'user.name=test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'main')
            git('sparse-checkout', 'set', '--cone', 'crates')
            env = dict(os.environ, CARGO_TARGET_DIR=str(root / 'target'))
            subprocess.run(['bash', '-ec', textwrap.dedent(writer.split('run: |\n')[1])], cwd=root, env=env, check=True)
            pack = (root / 'sources.pack').read_bytes()
            self.assertEqual(int.from_bytes(pack[8:12], 'big'), 1)
            (root / 'crates/lib.rs').write_text('edited')
            git('add', 'crates/lib.rs')
            git('index-pack', '--stdin', input=pack)
            self.assertEqual(git('show', ':crates/lib.rs'), b'edited')
            self.assertFalse((root / 'other/lib.rs').exists())

    def test_early_packaging_propagates_failures_even_after_a_format_is_ready(self):
        workflow = (REPO / '.github/workflows/linux.yml').read_text()
        self.assertIn("needs.gpui-scripts.result == 'success'", workflow)
        self.assertIn('extra+=(flatpak)', workflow)
        start = workflow.split('name: Start tar, deb and AppImage compression', 1)[1].split('run: |\n', 1)[1]
        start = textwrap.dedent(start.split('      - name: Wait for release tools', 1)[0])
        verify = workflow.split('name: Package and verify Linux GPUI release', 1)[1].split('run: |\n', 1)[1]
        verify = textwrap.dedent(verify.split('\n      - ', 1)[0]).replace('${{ steps.ubo.outputs.ext_dir }}', 'ubo')
        for rc in (0, 42):
            with self.subTest(rc=rc), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                release = root / 'scripts/linux/release.sh'
                release.parent.mkdir(parents=True)
                release.write_text("""#!/bin/sh
echo "$DPKG_DEB_THREADS_MAX $*" >> calls
mkdir linux
touch linux/provenance.txt linux/.ready-deb linux/Ardia-1.0.0-linux-arm64.deb
exit "$RESULT"
""")
                release.chmod(0o755)
                for tool in ('xz', 'dpkg-deb', 'readelf', 'nproc'):
                    (root / tool).write_text('#!/bin/sh\necho 4\n')
                    (root / tool).chmod(0o755)
                (root / 'chrome').write_text('ArdiaAppStart ardia-shared-wayland-display')
                (root / 'libwayland-client.so.0').touch()
                env = dict(os.environ, RUNNER_TEMP=scratch, PATH=f'{scratch}:{os.environ["PATH"]}', CPU='arm64',
                           LANE='deb', VERSION='1.0.0', ENGINE_DIR=scratch, UBO_DIR='ubo', RESULT=str(rc),
                           GITHUB_ENV=str(root / 'env'), GITHUB_STEP_SUMMARY=str(root / 'summary'))
                command = start + '\nwait\nset -a; source ./env; set +a\npython3() { echo 2; }\n' + verify
                result = subprocess.run(['bash', '-ec', command], cwd=root, env=env, capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode, int(rc != 0), result.stdout + result.stderr)
                calls = (root / 'calls').read_text().splitlines()
                self.assertEqual(len(calls), 1)
                self.assertTrue(calls[0].startswith('4 --cpu arm64 1.0.0 '))
                self.assertTrue(calls[0].endswith('--skip-smoke --external-flatpak --ci-lane deb'))
                self.assertEqual((root / 'linux/deb-provenance.txt').exists(), rc == 0)

    def test_release_apt_installs_only_each_formats_tools(self):
        workflow = (REPO / '.github/workflows/linux.yml').read_text()

        def step(name):
            body = workflow.split(f'name: {name}\n', 1)[1].split('|\n', 1)[1]
            return textwrap.dedent(body.split('\n      - ', 1)[0])

        packages = step('Runtime and packaging tools (release)')
        flatpak = step('Start Flatpak release tools')
        wait = step('Wait for release tools')
        apt_meta = workflow.split('      - id: apt-meta\n        run: |\n', 1)[1].split('\n      - ', 1)[0]
        self.assertIn("linux-release-${{ matrix.lane == 'appimage' && 'deb' || matrix.lane }}-", workflow)
        self.assertIn('linux-release-flatpak-', workflow)
        self.assertNotIn('steps.apt-meta.outputs.lane', workflow)
        keys = {}
        for lane in ('tar', 'deb', 'appimage', 'rpm'):
            with tempfile.TemporaryDirectory() as scratch:
                out = pathlib.Path(scratch) / 'out'
                env_file = pathlib.Path(scratch) / 'env'
                resolved = 'deb' if lane == 'appimage' else lane
                script = (
                    textwrap.dedent(apt_meta)
                    .replace("${{ matrix.lane == 'appimage' && 'deb' || matrix.lane }}", resolved)
                    .replace('${{ env.MACHINE }}', 'x86_64')
                )
                subprocess.run(
                    ['bash', '-ec', script],
                    env=dict(os.environ, GITHUB_OUTPUT=str(out), GITHUB_ENV=str(env_file)),
                    check=True,
                )
                keys[lane] = dict(line.split('=', 1) for line in out.read_text().splitlines())['key']
        self.assertEqual(keys['appimage'], keys['deb'])
        self.assertIn('-linux-release-tar-', keys['tar'])
        self.assertIn('-linux-release-rpm-', keys['rpm'])
        for lane, cpu, missing, expected in (
            ('tar', 'x64', '', 0),
            ('tar', 'arm64', '', 0),
            ('tar', 'x64', 'flatpak', 0),
            ('tar', 'x64', 'xvfb', 42),
            ('tar', 'arm64', 'sway', 42),
            ('deb', 'x64', '', 0),
            ('deb', 'arm64', '', 0),
            ('deb', 'arm64', 'dpkg', 42),
            ('appimage', 'x64', 'rpm', 0),
            ('appimage', 'arm64', 'xvfb', 0),
            ('rpm', 'x64', '', 0),
            ('rpm', 'x64', 'createrepo-c', 0),
            ('rpm', 'x64', 'gnupg', 0),
            ('rpm', 'x64', 'rpm', 42),
            ('rpm', 'arm64', 'gnupg', 0),
            ('flatpak', 'x64', '', 0),
            ('flatpak', 'arm64', 'flatpak', 0),
        ):
            start = flatpak if lane == 'flatpak' else packages
            with self.subTest(cpu=cpu, missing=missing, lane=lane), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                apt = root / 'scripts/linux/apt-install.sh'
                apt.parent.mkdir(parents=True)
                apt.write_text('''#!/bin/sh
[ "$ARDIA_APT_EATMYDATA" = 1 ] || exit 99
echo "$*" >> calls
case " $* " in *" $MISSING "*) exit 42 ;; esac
''')
                apt.chmod(0o755)
                (root / 'sysctl').write_text('#!/bin/sh\necho 0\n')
                (root / 'sysctl').chmod(0o755)
                env = dict(os.environ, PATH=f'{scratch}:{os.environ["PATH"]}', RUNNER_TEMP=scratch, CPU=cpu,
                           LANE=lane, MISSING=missing, GITHUB_ENV=str(root / 'env'), GITHUB_OUTPUT=str(root / 'output'))
                subprocess.run(['bash', '-ec', start + '\nwait'], cwd=root, env=env, check=True, timeout=5)
                joined = subprocess.run(['bash', '-ec', wait], cwd=root, env=env, capture_output=True, text=True, timeout=10)
                self.assertEqual(joined.returncode, expected, joined.stdout + joined.stderr)
                self.assertEqual((root / 'env').read_text(), 'LD_PRELOAD=\n')
                outputs = (root / 'output').read_text().splitlines() if (root / 'output').exists() else []
                self.assertEqual('installed=true' in outputs, not expected and not (start == flatpak and missing))
                calls = (root / 'calls').read_text().splitlines()
                if start == packages:
                    required = set(calls[0].split())
                    self.assertTrue({'binutils', 'dpkg', 'xz-utils', 'zstd'} <= required)
                    self.assertFalse({'createrepo-c', 'gnupg', 'flatpak', 'flatpak-builder', 'fakeroot'} & required)
                    for tool in ('xvfb', 'xauth', 'mesa-vulkan-drivers', 'gdb'):
                        self.assertEqual(tool in required, lane == 'tar' or cpu == 'x64')
                    for tool in ('sway', 'grim', 'wtype', 'wf-recorder'):
                        self.assertEqual(tool in required, lane == 'tar')
                    for tool in ('rpm', 'cpio'):
                        self.assertEqual(tool in required, lane == 'rpm')
                    self.assertEqual(len(calls), 1)
                else:
                    self.assertIn('finished=true', outputs)
                    self.assertEqual(len(calls), 1)
                    self.assertIn('flatpak flatpak-builder ostree', calls[0])

    @unittest.skipUnless(shutil.which('cargo') or os.environ.get('CI'), 'needs cargo')
    def test_every_in_tree_crate_the_linux_binaries_build_from_triggers_the_linux_workflow(self):
        paths = linux_pull_request_paths()
        crates = in_tree_crates(BINARIES)
        self.assertIn('crates/ardia-app-host', crates)
        missed = [crate for crate in crates if not any(fnmatch.fnmatchcase(f'{crate}/Cargo.toml', glob) for glob in paths)]
        self.assertEqual(missed, [], 'add these crates to the Linux workflow paths in .github/workflows/linux.yml')

    def test_only_versioned_builds_use_the_release_profile(self):
        workflow = (REPO / '.github/workflows/linux.yml').read_text()
        build = workflow.split('      - name: Build binaries\n', 1)[1].split('          ) >"$work/app.log"', 1)[0]
        command = build.split('          (\n', 1)[1]
        for release, fast in (('false', '0'), ('false', '1'), ('true', '0')):
            with self.subTest(release=release, fast=fast), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                script = root / 'scripts/linux/build-gpui.sh'
                script.parent.mkdir(parents=True)
                script.write_text('#!/bin/sh\necho "$FAST_CI $CARGO_INCREMENTAL $*"\n')
                script.chmod(0o755)
                env = dict(os.environ, RELEASE_MODE=release, FAST_CI=fast, CPU='x64', work=scratch,
                           CARGO_INCREMENTAL='0', STICKY_ROOT='/sticky')
                subprocess.run(['bash', '-euc', command], cwd=root, env=env, check=True)
                profile = ' --profile ci-package' if release == 'false' else ''
                target_dir = '/sticky/target' if fast == '1' else '/sticky/target-zigbuild'
                self.assertEqual((root / 'app-lib.path').read_text().strip(),
                                 f'{fast} {int(release == "false")} app-lib --cpu x64{profile} --target-dir {target_dir}')

    def test_native_lanes_partition_the_default_release_formats_and_provenance(self):
        script = (REPO / 'scripts/linux/release.sh').read_text()
        select = script[script.index('builds_lane()'):script.index('pkg_pid=""')]
        provenance = script[script.index('write_provenance()'):script.index('\nif [ "$skip_smoke" = 0 ]')]
        fixture = """
            out=. version=1.0.0 channel=stable cpu=x64 dirty= exact=1 head_key=k engine=/engine app_lib=app
            package_name=tar.xz deb_name=deb rpm_name=rpm appimage_name=AppImage srcpkg_name=arch cli_name=cli
            flatpak_built=1 defer_flatpak_repo=external rpm_dropped= cli_args=(--cli cli) symbols_name=symbols symbols_dropped=
            git() { echo commit; }
            sha256sum() { echo abc; }
            python3() { echo 'plugin cli pinned'; }
            for file in tar.xz deb rpm AppImage arch cli symbols; do echo abc > "$file.sha256"; done
        """
        for lane, flags, rows in (
            ('tar', ['--destination', './tar.xz'], ['package', 'flatpak', 'arch', 'symbols']),
            ('deb', ['--deb', './deb'], ['deb']),
            ('rpm', [], ['rpm']),
            ('appimage', ['--appimage', './AppImage'], ['appimage']),
            ('all', ['--destination', './tar.xz', '--deb', './deb', '--appimage', './AppImage'],
             ['package', 'deb', 'rpm', 'appimage', 'flatpak', 'arch', 'symbols']),
        ):
            with self.subTest(lane=lane), tempfile.TemporaryDirectory() as scratch:
                command = fixture + select + 'echo "${formats[@]:-}"\n' + provenance
                result = subprocess.run(['bash', '-euc', command], cwd=scratch, env=dict(os.environ, lane=lane),
                                        capture_output=True, text=True, check=True, timeout=5)
                self.assertEqual(result.stdout.split(), flags)
                lines = (pathlib.Path(scratch) / 'provenance.txt').read_text().splitlines()
                self.assertEqual([line.split()[0] for line in lines[6:]], rows + ['cli'])

    def test_only_fast_ci_packages_skip_the_glibc_baseline(self):
        workflow = (REPO / '.github/workflows/linux.yml').read_text()
        self.assertEqual(workflow.count("FAST_CI: ${{ (env.FULL != 'true' && env.RELEASE_MODE != 'true') && '1' || '0' }}"), 1)
        self.assertEqual(workflow.count('--allow-host-glibc'), 1)
        self.assertIn('          if [ "$FULL" != true ] && [ "$RELEASE_MODE" != true ]; then\n'
                      '            args+=(--allow-host-glibc)\n'
                      '          fi\n', workflow)
        verify_job = workflow[workflow.index('\n  gpui-verify:\n'):]
        self.assertIn("      RELEASE_MODE: ${{ inputs.version != '' && 'true' || 'false' }}\n", verify_job[:verify_job.index('    steps:')])
        for script in ('release.sh', 'release-assets.sh', 'update-helper-test.sh', 'build-gpui.sh'):
            self.assertNotIn('--allow-host-glibc', (REPO / 'scripts/linux' / script).read_text(), script)


if __name__ == '__main__':
    unittest.main()
