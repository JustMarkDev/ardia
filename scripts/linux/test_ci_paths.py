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

    def test_release_apt_installs_required_tools_before_optional_tools(self):
        workflow = (REPO / '.github/workflows/linux.yml').read_text()

        def step(name):
            body = workflow.split(f'name: {name}\n', 1)[1].split('|\n', 1)[1]
            return textwrap.dedent(body.split('\n      - ', 1)[0])

        packages = step('Runtime and packaging tools (release)')
        flatpak = step('Start Flatpak release tools')
        wait = step('Wait for release tools')
        for start, cpu, missing, expected in (
            (packages, 'x64', '', 0),
            (packages, 'arm64', '', 0),
            (packages, 'x64', 'createrepo-c', 0),
            (packages, 'arm64', 'gnupg', 0),
            (packages, 'x64', 'flatpak', 0),
            (packages, 'x64', 'xvfb', 42),
            (flatpak, 'x64', '', 0),
            (flatpak, 'arm64', 'flatpak', 0),
        ):
            with self.subTest(cpu=cpu, missing=missing, tools=start == flatpak), tempfile.TemporaryDirectory() as scratch:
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
                           MISSING=missing, GITHUB_ENV=str(root / 'env'), GITHUB_OUTPUT=str(root / 'output'))
                subprocess.run(['bash', '-ec', start + '\nwait'], cwd=root, env=env, check=True, timeout=5)
                joined = subprocess.run(['bash', '-ec', wait], cwd=root, env=env, capture_output=True, text=True, timeout=10)
                self.assertEqual(joined.returncode, expected, joined.stdout + joined.stderr)
                self.assertEqual((root / 'env').read_text(), 'LD_PRELOAD=\n')
                outputs = (root / 'output').read_text().splitlines() if (root / 'output').exists() else []
                self.assertEqual('installed=true' in outputs, not expected and not (start == flatpak and missing))
                calls = (root / 'calls').read_text().splitlines()
                if start == packages:
                    self.assertIn('xvfb', calls[0].split())
                    self.assertFalse({'createrepo-c', 'gnupg', 'flatpak'}.intersection(calls[0].split()))
                    optional = ['createrepo-c gnupg', 'flatpak'] if cpu == 'x64' else ['createrepo-c gnupg']
                    self.assertEqual(calls[1:], [] if expected else optional)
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
                self.assertEqual((root / 'app-lib.path').read_text().strip(),
                                 f'{fast} {int(release == "false")} app-lib --cpu x64{profile} --target-dir /sticky/target')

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
