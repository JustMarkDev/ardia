import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "container_partitions"
SOURCES = [ROOT / "ac_container_partitions.cc"]


class ContainerPartitionTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_container_tabs_start_in_their_own_partition_whatever_they_load_first(self):
        with tempfile.TemporaryDirectory(prefix="ardia-container-partitions-") as directory:
            executable = pathlib.Path(directory) / "container-partitions"
            compiled = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
                "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
                "-I", str(STUBS), "-I", str(ROOT.parents[2]),
                *map(str, SOURCES), str(STUBS / "scenarios.cc"), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("container partition scenarios passed", result.stdout)


if __name__ == "__main__":
    unittest.main()
