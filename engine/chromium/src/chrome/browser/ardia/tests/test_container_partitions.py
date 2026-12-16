import pathlib
import shutil
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "container_partitions"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class ContainerPartitionTests(unittest.TestCase):
    def test_container_tabs_start_in_their_own_partition_whatever_they_load_first(self):
        sources = [ROOT / name for name in ["ac_container_partitions.cc"]]
        build_and_run(self, [*sources, STUBS / "scenarios.cc"], [STUBS, ROOT.parents[2]], "container partition scenarios passed")


if __name__ == "__main__":
    unittest.main()
