import os
import pathlib
import platform
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

TESTS_DIR = pathlib.Path(__file__).resolve().parent
CORE_DIR = TESTS_DIR.parent
SHARED_EXT = '.dylib' if platform.system() == 'Darwin' else '.so'
LIBRARIES = {
    'ardia_core': ['ardia_core'],
    'ardia_update': ['ardia_update'],
    'ardia_import': ['ardia_import'],
    'ardia_apple': ['ardia_core', 'ardia_import'],
}


def make_executable(path, content):
    path.write_text(content)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def populate_profile(profile_dir, include_dir):
    sys.path.insert(0, str(TESTS_DIR))
    try:
        import check_exports
        declared = check_exports.declared
    finally:
        sys.path.pop(0)
    profile_dir.mkdir(parents=True, exist_ok=True)
    prefix = '_' if platform.system() == 'Darwin' else ''
    for name, headers in LIBRARIES.items():
        exports = sorted(set().union(*(declared(include_dir / f'{h}.h') for h in headers)))
        body = '\n'.join(f'{prefix}{sym}' for sym in exports) + '\n'
        (profile_dir / f'lib{name}{SHARED_EXT}').write_text(body)
        (profile_dir / f'lib{name}.a').write_text(body)


class CheckExportsTest(unittest.TestCase):

    def test_cargo_target_dir_and_profile_do_not_fall_back_to_target_release(self):
        with tempfile.TemporaryDirectory(prefix='check-exports-') as tmp:
            root = pathlib.Path(tmp)
            core = root / 'core-rs'
            (core / 'tests').mkdir(parents=True)
            shutil.copy2(TESTS_DIR / 'check_exports.py', core / 'tests/check_exports.py')
            shutil.copytree(CORE_DIR / 'include', core / 'include')
            populate_profile(core / 'target/release', core / 'include')

            fake_bin = root / 'bin'
            fake_bin.mkdir()
            sysroot = root / 'sysroot'
            nm_path = sysroot / 'lib/rustlib/fake-host/bin/llvm-nm'
            nm_path.parent.mkdir(parents=True)
            log_path = root / 'nm.log'
            make_executable(
                fake_bin / 'rustc',
                '#!/usr/bin/env bash\n'
                'if [ "$1" = "--print" ] && [ "$2" = "sysroot" ]; then\n'
                f'  printf "%s\\n" "{sysroot}"\n'
                '  exit 0\n'
                'fi\n'
                'printf "host: fake-host\\n"\n',
            )
            make_executable(
                nm_path,
                '#!/usr/bin/env bash\n'
                'set -euo pipefail\n'
                'lib="${@: -1}"\n'
                f'printf "%s\\n" "$lib" >> "{log_path}"\n'
                'cat "$lib"\n',
            )

            base_env = {k: v for k, v in os.environ.items() if k != 'CARGO_TARGET_DIR'}
            base_env['PATH'] = f'{fake_bin}:{base_env.get("PATH", "")}'
            checker = str(core / 'tests/check_exports.py')

            default_run = subprocess.run([sys.executable, '-I', checker], env=base_env, capture_output=True, text=True)
            self.assertEqual(default_run.returncode, 0, default_run.stderr)

            other_target = root / 'other-target'
            other_target.mkdir()
            fast_env = {**base_env, 'CARGO_TARGET_DIR': str(other_target)}
            log_path.write_text('')

            missing = subprocess.run(
                [sys.executable, '-I', checker, '--profile', 'release-fast'],
                env=fast_env,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn(str(other_target / 'release-fast'), missing.stderr)
            self.assertEqual(log_path.read_text(), '')

            populate_profile(other_target / 'release-fast', core / 'include')
            present = subprocess.run(
                [sys.executable, '-I', checker, '--profile', 'release-fast'],
                env=fast_env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(present.returncode, 0, present.stderr)
            checked_paths = [line for line in log_path.read_text().splitlines() if line]
            self.assertTrue(checked_paths)
            expected_prefix = str(other_target / 'release-fast') + os.sep
            for path in checked_paths:
                self.assertTrue(path.startswith(expected_prefix), path)


if __name__ == '__main__':
    unittest.main()
