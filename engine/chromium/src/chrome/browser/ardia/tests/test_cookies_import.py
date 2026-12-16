import pathlib
import shutil
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "cookies_import"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class CookiesImportTests(unittest.TestCase):
    def test_carry_back_keeps_chromiums_same_site_and_host_only_cookies(self):
        sources = [ROOT / name for name in ["ac_cookies.cc"]]
        build_and_run(self, [*sources, STUBS / "scenarios.cc"], [STUBS, ROOT.parents[2]], "cookies import scenarios passed")


if __name__ == "__main__":
    unittest.main()
