import pathlib
import shutil
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "token_grants"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class TokenGrantTests(unittest.TestCase):
    def test_a_token_lives_exactly_as_long_as_its_approval(self):
        sources = [ROOT / name for name in ["ac_cli_token_grants.cc"]]
        build_and_run(self, [*sources, STUBS / "scenarios.cc"], [STUBS, ROOT.parents[2]], "token grant scenarios passed")


if __name__ == "__main__":
    unittest.main()
