from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class PipGlassLayoutTests(unittest.TestCase):
    def test_layout_matches_safari_and_fits_every_window_size(self):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        tests = Path(__file__).resolve().parent
        with tempfile.TemporaryDirectory(prefix='ardia-pip-glass-') as directory:
            binary = Path(directory) / 'layout'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(tests.parent / 'pip'),
                            str(tests / 'pip_glass_layout.cc'), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True, timeout=10)


if __name__ == '__main__':
    unittest.main()
