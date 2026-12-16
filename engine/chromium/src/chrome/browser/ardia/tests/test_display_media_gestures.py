import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
REPO = TESTS.parents[6]
SCENARIOS = TESTS / "display_media_gestures" / "scenarios.cc"
ARDIACORE = REPO / "engine" / "ardiacore" / "src"
PAGE_CHANNEL = ARDIACORE / "ardia" / "core" / "ac_page_channel.mm"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class DisplayMediaGestureTests(unittest.TestCase):
    def test_recent_gestures_cover_a_popup_click_and_stay_bounded(self):
        with tempfile.TemporaryDirectory(prefix="ardia-display-media-gestures-") as directory:
            executable = pathlib.Path(directory) / "gestures"
            build = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
                "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
                "-I", str(ARDIACORE), str(SCENARIOS), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("display media gesture scenarios passed", result.stdout)


class DisplayMediaPageChannelTests(unittest.TestCase):
    def test_the_page_channel_counts_related_window_gestures_and_answers_refusals(self):
        source = PAGE_CHANNEL.read_text()
        self.assertIn("FrameReceivedUserActivation", source)
        self.assertIn("GetFirstWebContentsInLiveOriginalOpenerChain", source)
        self.assertIn("RefuseDisplayMedia", source)


if __name__ == "__main__":
    unittest.main()
