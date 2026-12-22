import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

from sanitized_scenarios import build


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
FAKES = TESTS / "profile_deletion"
SOURCE = ROOT / "ac_profile_deletion.cc"
HEADER = ROOT / "ac_profile_deletion.h"
FILES = {"Cookies": b"session\x00id", "History": b"visited", "Login Data": b"secret", "Network/Trust Tokens": b"\xff\x00"}


def contents(folder):
    return {str(path.relative_to(folder)): path.read_bytes() if path.is_file() else None for path in sorted(folder.rglob("*"))}


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class ProfileDeletionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.built = tempfile.TemporaryDirectory(prefix="ardia-profile-deletion-")
        cls.addClassCleanup(cls.built.cleanup)
        stubs = pathlib.Path(cls.built.name, "stubs")
        for name in re.findall(r'#include "([^"]+)"', SOURCE.read_text() + HEADER.read_text()):
            if name != "chrome/browser/ardia/ac_profile_deletion.h":
                stub = stubs / name
                stub.parent.mkdir(parents=True, exist_ok=True)
                stub.write_text('#pragma once\n#include "fake_chromium.h"\n')
        case = cls("test_a_profile_that_is_not_loaded_is_deleted_and_nothing_else")
        cls.program = build(case, cls.built.name, [SOURCE, FAKES / "scenarios.cc"], [stubs, FAKES, ROOT.parents[2]], "-O0")

    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="ardia-profile-data-")
        self.addCleanup(scratch.cleanup)
        self.data = pathlib.Path(scratch.name, "data")
        self.cache = pathlib.Path(scratch.name, "cache")
        for folder in ("Default", "Profile work", "Profile work2"):
            for name, body in FILES.items():
                for root in (self.data, self.cache):
                    file = root / folder / name
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_bytes(body + folder.encode())
            shortcut = self.data.parent / "apps" / folder
            shortcut.parent.mkdir(exist_ok=True)
            shortcut.touch()
        self.record("Default", "Profile work", "Profile work2")
        self.others = self.neighbours()

    def neighbours(self):
        return [contents(root / folder) for root in (self.data, self.cache) for folder in ("Default", "Profile work2")]

    def record(self, *folders):
        lines = [f"recorded={self.data / folder}" for folder in folders] + ["last_used=Profile work"]
        (self.data / "Local State").write_text("\n".join(lines) + "\n")

    def run_app(self, *step, code=0, **settings):
        ran = subprocess.run([str(self.program), str(self.data), *step], capture_output=True, text=True, timeout=30,
                             env={**os.environ, **settings})
        self.assertEqual(ran.returncode, code, ran.stdout + ran.stderr)
        return ran.stdout.splitlines()

    def state(self):
        return (self.data / "Local State").read_text().splitlines()

    def assert_only_work_is_gone(self):
        self.assertFalse((self.data / "Profile work").exists())
        self.assertFalse((self.cache / "Profile work").exists())
        self.assertEqual(self.neighbours(), self.others)

    def test_a_profile_that_is_not_loaded_is_deleted_and_nothing_else(self):
        self.assertEqual(self.run_app("delete", "Profile work"), ["gone", "after kept shut"])
        self.assert_only_work_is_gone()
        self.assertIn("last_used=Default", self.state())
        self.assertEqual(sorted(path.name for path in (self.data.parent / "apps").iterdir()), ["Default", "Profile work2"])

    def test_a_loaded_profile_is_deleted_and_nothing_else(self):
        self.assertEqual(self.run_app("loaded", "Profile work"), ["released", "gone", "after kept shut"])
        self.assert_only_work_is_gone()

    def test_a_profile_still_loading_is_deleted_once_it_has_loaded(self):
        self.assertEqual(self.run_app("loading", "Profile work"), ["early loaded", "released", "gone", "after kept shut"])
        self.assert_only_work_is_gone()

    def test_a_page_that_stays_open_leaves_the_data_for_the_next_launch(self):
        self.assertEqual(self.run_app("loaded", "Profile work", FAKE_PAGE_STAYS="1"), ["released", "left", "after kept shut"])
        self.assertTrue((self.data / "Profile work/Cookies").exists())
        self.run_app("launch")
        self.assert_only_work_is_gone()

    def test_a_crash_right_after_saving_or_halfway_finishes_at_the_next_launch(self):
        for crash in ("saved", "halfway"):
            with self.subTest(crash=crash):
                self.setUp()
                self.assertEqual(self.run_app("delete", "Profile work", code=9, FAKE_CRASH=crash), [])
                self.assertTrue((self.data / "Profile work/Login Data").exists())
                self.assertEqual((self.data / "Profile work/Cookies").exists(), crash == "saved")
                self.run_app("launch")
                self.assert_only_work_is_gone()
                self.assertFalse([line for line in self.state() if line.startswith("deleted=")])

    def test_a_locked_folder_is_retried_at_every_launch_and_never_loads(self):
        locked = {"FAKE_LOCKED": "Profile work", "FAKE_LOCKED_FOR": "1e9"}
        self.assertEqual(self.run_app("delete", "Profile work", **locked), ["left", "after kept shut"])
        for _ in range(3):
            self.assertEqual(self.run_app("launch", "Profile work", **locked), ["early kept shut", "late kept shut"])
            self.assertIn("deleted=Profile work", self.state())
            self.assertTrue((self.data / "Profile work/Cookies").exists())
        self.assertEqual(self.run_app("launch", "Profile work"), ["early kept shut", "late loaded"])
        self.assertEqual(list(contents(self.data / "Profile work")), ["Preferences"])
        self.assertEqual(self.neighbours(), self.others)

    def test_the_default_profile_links_and_unrecorded_folders_are_refused(self):
        outside = self.data.parent / "outside"
        shutil.copytree(self.data / "Default", outside)
        (self.data / "Profile link").symlink_to(outside)
        (self.data / "Profile stray").mkdir()
        (self.data / "Profile stray/Cookies").write_bytes(b"stray")
        self.record("Default", "Profile work", "Profile work2", "Profile link")
        before = contents(self.data.parent)
        folders = ("Default", "Profile link", "Profile stray", "..", ".", "", str(outside), "Profile work/../Default")
        self.assertEqual(self.run_app("each", *folders), ["refused"] * len(folders))
        self.assertFalse([line for line in self.state() if line.startswith("deleted=")])
        self.run_app("launch")
        after = contents(self.data.parent)
        self.assertEqual(after.pop("data/Local State") and after, before.pop("data/Local State") and before)

    def test_a_profile_that_was_never_opened_has_nothing_to_delete(self):
        self.assertEqual(self.run_app("delete", "Profile new")[0], "gone")

    def test_without_a_host_every_deletion_is_refused(self):
        self.assertEqual(self.run_app("hostless", "Profile work")[0], "refused")
        self.assertTrue((self.data / "Profile work/Cookies").exists())
        self.assertFalse([line for line in self.state() if line.startswith("deleted=")])

    def test_asking_again_waits_for_the_same_deletion_and_removes_nothing_itself(self):
        self.assertEqual(self.run_app("again", "Profile work"), ["untouched", "gone", "gone", "gone", "after kept shut"])
        self.assert_only_work_is_gone()

    def test_asking_after_a_restart_only_looks_whether_the_folder_is_gone(self):
        locked = {"FAKE_LOCKED": "Profile work", "FAKE_LOCKED_FOR": "2.5"}
        self.run_app("delete", "Profile work", **{**locked, "FAKE_LOCKED_FOR": "1e9"})
        self.assertEqual(self.run_app("restarted", "Profile work", **locked), ["left", "after kept shut"])
        self.assertTrue((self.data / "Profile work/Cookies").exists())

    def test_a_lock_that_ends_before_the_last_attempt_counts_as_gone(self):
        self.assertEqual(self.run_app("delete", "Profile work", FAKE_LOCKED="Profile work", FAKE_LOCKED_FOR="12"),
                         ["gone", "after kept shut"])
        self.assert_only_work_is_gone()

    def test_a_folder_written_back_after_the_last_attempt_does_not_count_as_gone(self):
        self.assertEqual(self.run_app("delete", "Profile work", FAKE_WRITTEN_BACK="Profile work"), ["left", "after kept shut"])
        self.assertTrue((self.data / "Profile work/Cookies").exists())
        self.run_app("launch")
        self.assert_only_work_is_gone()


class ProfileDeletionWiringTests(unittest.TestCase):
    def setUp(self):
        self.repo = ROOT.parents[5]
        self.core = self.repo / "engine/ardiacore/src/ardia/core"
        self.linux = self.repo / "engine/ardiacore-linux/src/ardia/linux"
        self.windows = self.repo / "scripts/windows/engine/src/ardia/win"

    def assert_in_order(self, text, *parts):
        at = 0
        for part in parts:
            found = text.find(part, at)
            self.assertGreaterEqual(found, 0, part)
            at = found + len(part)

    def test_the_mac_installs_its_host_before_startup(self):
        self.assert_in_order((self.core / "ac_main_delegate.cc").read_text(), "CreateBrowserMainParts(is_integration_test)",
                             "AddParts(std::make_unique<ardia::ProfileDeletionParts>(", "MacProfileDeletionHost()")
        self.assert_in_order((self.core / "ardiacore_engine.mm").read_text(), "class MacDeletionHost : public ardia::ProfileDeletionHost",
                             "NoteProfileDeleting(profile);", "WindowHost::ReleaseProfileKeepAlives(profile);")

    def test_windows_installs_its_host_for_both_shells(self):
        main = (self.windows / "main.cc").read_text()
        self.assertEqual(main.count("  AddProfileDeletionParts(main_parts);"), 2)
        self.assert_in_order(main, "class WindowsProfileDeletionHost : public ardia::ProfileDeletionHost",
                             "Host::Get()->ForgetProfile(profile);", "std::make_unique<WindowsProfileDeletionHost>()")

    def test_linux_installs_its_host_before_chromiums_own_clean_up(self):
        patch = (self.repo / "engine/patches/chromium-ardia-linux-layer.patch").read_text()
        self.assert_in_order(patch, " void ChromeBrowserMainParts::PreProfileInit() {", "+  ardia::AddLinuxParts(this);", "@@ ")
        self.assert_in_order((self.linux / "ac_linux_host.cc").read_text(), "void AddLinuxParts(ChromeBrowserMainParts* parts) {",
                             "std::make_unique<ProfileDeletionParts>(", "ardiacore::LinuxProfileDeletionHost()")
        self.assert_in_order((self.linux / "ac_linux_app_host.cc").read_text(), "class LinuxDeletionHost : public ardia::ProfileDeletionHost",
                             "TheHost().ForgetProfile(profile);")

    def test_every_host_loads_profiles_through_the_check(self):
        retired = self.linux / "ac_linux_profile_service.cc"
        for folder in (self.core, self.windows, self.repo / "engine/ardiacore-desktop/src", self.linux, ROOT):
            for source in [*folder.rglob("*.cc"), *folder.rglob("*.mm")]:
                if source not in (SOURCE, retired) and TESTS not in source.parents:
                    self.assertNotRegex(source.read_text(), r"CreateProfileAsync\(|MaybeScheduleProfileForDeletion\(", str(source))


if __name__ == "__main__":
    unittest.main()
