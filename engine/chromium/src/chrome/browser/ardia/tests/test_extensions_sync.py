import pathlib
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class ExtensionSyncTests(unittest.TestCase):
    def test_install_during_a_full_check_and_retry(self):
        source = (TESTS.parent / "ac_extensions_sync_apply.cc").read_text()
        helper = source.index("void CheckForUpdatesSoon(")
        prefs = source.index("void ExtensionSync::PresetPrefs(")
        reconcile = source.index("base::DictValue ExtensionSync::Reconcile(")
        with tempfile.TemporaryDirectory(prefix="ardia-extensions-sync-") as directory:
            include = pathlib.Path(directory) / "install.inc"
            include.write_text(source[helper:source.index("\n}", helper) + 2] + "\n" + source[prefs:reconcile])
            build_and_run(
                self, [TESTS / "extension_replica/install.cc"], [directory, TESTS / "extension_replica"],
                "extension sync installs passed", directory,
            )


if __name__ == "__main__":
    unittest.main()
