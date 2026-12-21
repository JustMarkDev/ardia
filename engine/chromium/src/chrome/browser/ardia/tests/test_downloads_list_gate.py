import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
SCENARIOS = TESTS / "downloads_list_gate" / "scenarios.cc"


def body(source, signature):
    start = source.index(signature)
    depth = 0
    for at in range(source.index("{", start), len(source)):
        depth += {"{": 1, "}": -1}.get(source[at], 0)
        if depth == 0:
            return source[start:at + 1]
    raise AssertionError(f"no body for {signature}")


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class DownloadsListGateTests(unittest.TestCase):
    def test_lists_wait_for_history_under_sanitizers(self):
        with tempfile.TemporaryDirectory(prefix="ardia-downloads-list-gate-") as directory:
            executable = pathlib.Path(directory) / "gate"
            build = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
                "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
                "-I", str(ROOT.parents[2]), str(SCENARIOS), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("downloads list gate scenarios passed", result.stdout)


class DownloadsListWiringTests(unittest.TestCase):
    def setUp(self):
        self.source = (ROOT / "ac_downloads.cc").read_text()

    def test_the_list_call_goes_through_the_gate(self):
        listed = body(self.source, "AC_PROFILE_CALL(ac_downloads_list)")
        self.assertIn(".List(call.TakeReply())", listed)
        self.assertNotIn("SendLarge", listed)
        self.assertIn("gate_.Ask(std::move(reply))", body(self.source, "void List(Reply reply)"))

    def test_the_regular_profile_awaits_its_history_and_starts_loading_it(self):
        made = body(self.source, "explicit DownloadsState(Profile* profile)")
        self.assertIn("LoadHistory(profile);", made)
        self.assertRegex(made, r"if \(!watch->loaded\(\)\) \{\s*gate_\.Await\(watch\.get\(\)\);")
        loads = body(self.source, "static void LoadHistory(Profile* profile)")
        self.assertIn("IsOffTheRecord()", loads)
        self.assertIn("InitializeHistory(", loads)
        self.assertNotIn("gate_.Await", body(self.source, "void OnOffTheRecordProfileCreated(Profile* off_the_record)"))

    def test_loading_or_going_down_answers_and_release_lets_go(self):
        for hook in ("void Watch::OnManagerInitialized(", "void Watch::OnManagerGoingDown("):
            hooked = body(self.source, hook)
            self.assertIn("loaded_ = true;", hooked)
            self.assertIn("owner_->WatchLoaded(this);", hooked)
        self.assertIn("gate_.Loaded(watch)", body(self.source, "void WatchLoaded(Watch* watch)"))
        self.assertIn("gate_.Close()", body(self.source, "void Release() override"))
        fields = body(self.source, "class Watch : public")
        self.assertLess(fields.index("bool loaded_ = false;"), fields.index("download::AllDownloadItemNotifier notifier_;"),
                        "loaded_ is set by the notifier's constructor, so it must be built first")


if __name__ == "__main__":
    unittest.main()
