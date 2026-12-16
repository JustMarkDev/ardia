#!/usr/bin/env python3
import fnmatch
import json
import os
import pathlib
import shutil
import subprocess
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
    @unittest.skipUnless(shutil.which('cargo') or os.environ.get('CI'), 'needs cargo')
    def test_every_in_tree_crate_the_linux_binaries_build_from_triggers_the_linux_workflow(self):
        paths = linux_pull_request_paths()
        crates = in_tree_crates(BINARIES)
        self.assertIn('crates/ardia-app-host', crates)
        missed = [crate for crate in crates if not any(fnmatch.fnmatchcase(f'{crate}/Cargo.toml', glob) for glob in paths)]
        self.assertEqual(missed, [], 'add these crates to the Linux workflow paths in .github/workflows/linux.yml')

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
