import pathlib
import shutil
import sys
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "control_file"

BUILD_CONFIG = f"""#pragma once
#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag())
#define BUILDFLAG_INTERNAL_IS_MAC() ({int(sys.platform == "darwin")})
#define BUILDFLAG_INTERNAL_IS_LINUX() ({int(sys.platform.startswith("linux"))})
"""


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class ControlFileTests(unittest.TestCase):
    def test_the_token_is_published_only_where_nobody_else_can_reach_it(self):
        with tempfile.TemporaryDirectory(prefix="ardia-control-file-") as scratch:
            generated = pathlib.Path(scratch)
            (generated / "build").mkdir()
            (generated / "build/build_config.h").write_text(BUILD_CONFIG)
            build_and_run(
                self,
                [ROOT / "ac_cli_control_file.cc", STUBS / "scenarios.cc"],
                [generated, STUBS, TESTS / "cli_fastpaths", ROOT.parents[2]],
                "control file scenarios passed",
            )


if __name__ == "__main__":
    unittest.main()
