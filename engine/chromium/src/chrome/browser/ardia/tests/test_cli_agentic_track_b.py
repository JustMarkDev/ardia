import pathlib
import shutil
import sys
import tempfile
import unittest

import sanitized_scenarios


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
TRACK_B = TESTS / "cli_agentic_track_b"
TRACK_B_STUBS = TRACK_B / "stubs"
FASTPATHS = TESTS / "cli_fastpaths"
MEDIA_LEAN = TESTS / "cli_media_lean"

BUILD_CONFIG = (
    "#pragma once\n"
    "#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag())\n"
    "#define BUILDFLAG_INTERNAL_IS_WIN() (0)\n"
    f"#define BUILDFLAG_INTERNAL_IS_MAC() ({1 if sys.platform == 'darwin' else 0})\n"
    f"#define BUILDFLAG_INTERNAL_IS_LINUX() ({1 if sys.platform.startswith('linux') else 0})\n"
)


def build_and_run(test, sources, includes, passed):
    with tempfile.TemporaryDirectory(prefix="ardia-cli-track-b-") as directory:
        root_dir = pathlib.Path(directory)
        (root_dir / "build").mkdir()
        (root_dir / "build" / "build_config.h").write_text(BUILD_CONFIG)
        sanitized_scenarios.build_and_run(test, sources, [*includes, root_dir], passed, directory)


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class CliAgenticTrackBTests(unittest.TestCase):
    def test_page_delta_and_ref_store_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_tab_report.cc",
                TRACK_B / "page_delta_scenarios.cc",
            ],
            [TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b page delta scenarios passed",
        )

    def test_network_ring_and_page_signals_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_network_ring.cc",
                ROOT / "ac_cli_console_ring.cc",
                ROOT / "ac_cli_page_signals.cc",
                TRACK_B / "network_ring_scenarios.cc",
            ],
            [TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b network ring scenarios passed",
        )

    def test_screenshot_som_ref_crop_and_hash_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_screenshot.cc",
                ROOT / "ac_cli_screenshot_args.cc",
                ROOT / "ac_cli_screenshot_budget.cc",
                ROOT / "ac_cli_screenshot_encode.cc",
                ROOT / "ac_cli_screenshot_frames.cc",
                ROOT / "ac_cli_screenshot_som.cc",
                ROOT / "ac_cli_devtools_sessions.cc",
                TRACK_B / "screenshot_som_scenarios.cc",
            ],
            [TRACK_B_STUBS, MEDIA_LEAN, FASTPATHS, ROOT.parents[2]],
            "track b screenshot som scenarios passed",
        )

    def test_atomic_act_settle_observe_under_sanitizers(self):
        build_and_run(
            self,
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_console_ring.cc",
                ROOT / "ac_cli_network_ring.cc",
                ROOT / "ac_cli_act_args.cc",
                ROOT / "ac_cli_act_reply.cc",
                ROOT / "ac_cli_act.cc",
                TRACK_B / "act_scenarios.cc",
            ],
            [TRACK_B / "act_stubs", TRACK_B_STUBS, FASTPATHS, ROOT.parents[2]],
            "track b act scenarios passed",
        )


if __name__ == "__main__":
    unittest.main()
