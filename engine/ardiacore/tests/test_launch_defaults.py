import os
from pathlib import Path
import subprocess
import tempfile
import unittest


class LaunchDefaultsTests(unittest.TestCase):
    def test_extension_gc_and_lazy_service_overrides(self):
        tests = Path(__file__).resolve().parent
        source = tests.parent / 'src'
        fixtures = tests.parents[2] / 'packages/ardiacore/tests/fixtures/feature-switches'
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / 'launch-defaults'
            subprocess.run([
                os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                '-I', fixtures, '-I', source, source / 'ardia/core/ac_feature_switches.cc',
                tests / 'launch_defaults_test.cc', '-o', binary,
            ], check=True)
            subprocess.run([binary], check=True)
