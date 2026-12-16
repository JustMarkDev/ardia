import pathlib
import shutil
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "site_storage"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class SiteStorageTests(unittest.TestCase):
    def test_carried_storage_stops_at_a_clear_and_hosts_resolve_in_any_case(self):
        sources = [ROOT / name for name in ["ac_local_storage.cc", "ac_browsing_data.cc", "ac_site_data_clear.cc", "ac_registrable_domains.cc"]]
        build_and_run(self, [*sources, STUBS / "scenarios.cc"], [STUBS, TESTS / "cookies_import", ROOT.parents[2]], "site storage scenarios passed")


if __name__ == "__main__":
    unittest.main()
