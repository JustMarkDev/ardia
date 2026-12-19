import importlib.util
from pathlib import Path
import unittest


spec = importlib.util.spec_from_file_location("gpui_plan", Path(__file__).with_name("gpui-plan.py"))
planner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(planner)


class MacosLintTest(unittest.TestCase):
    def setUp(self):
        self.packages = {
            f"crates/{name}": {"name": name, "dependencies": []}
            for name in ("ardia-app", "ardia-engine", "ardia-hotpatch", "ardia-webkit", "ardia-ui")
        }
        self.packages["crates/ardia-app"]["dependencies"].append({"path": str(planner.ROOT / "crates/ardia-ui")})

    def test_full_scope_lints_only_native_clippy_crates(self):
        scope = planner.plan(planner.cargo_packages(), [], full=True)
        self.assertTrue(scope["run_macos_lint"])
        self.assertEqual(scope["macos_lint_crates_csv"], "ardia-app,ardia-engine,ardia-hotpatch,ardia-webkit")

    def test_app_only_lint_can_reuse_the_main_package_set_without_expanding_tests(self):
        scope = planner.plan(self.packages, ["crates/ardia-app/src/view_mac.rs"])
        self.assertEqual(scope["macos_lint_crates_csv"], "ardia-app")
        self.assertEqual(scope["macos_crates_csv"], "ardia-app")
        self.assertEqual(scope["main_macos_lint_crates_csv"], "ardia-app,ardia-engine,ardia-hotpatch,ardia-webkit")

    def test_main_lint_scope_uses_only_current_workspace_members(self):
        del self.packages["crates/ardia-webkit"]
        for name in ("gpui", "gpui_macos", "ardia-mobile"):
            self.packages[f"crates/{name}"] = {"name": name, "dependencies": []}
        scope = planner.plan(self.packages, ["crates/ardia-engine/src/macos/view.mm"])
        self.assertEqual(scope["main_macos_lint_crates_csv"], "ardia-app,ardia-engine,ardia-hotpatch")
        self.assertEqual(scope["main_lint_crates_csv"], "ardia-app,ardia-engine,ardia-hotpatch,ardia-ui")

    def test_lint_follows_native_selection_including_reverse_dependencies(self):
        for paths, land, expected in (
            (["crates/ardia-engine/src/macos/view.mm"], False, "ardia-engine"),
            (["crates/ardia-ui/src/window_mac.rs"], False, "ardia-app"),
            (["crates/ardia-engine/src/lib.rs"], False, "none"),
            (["crates/ardia-engine/src/lib.rs"], True, "ardia-engine"),
            (["crates/ardia-engine/src/windows/view.rs"], True, "none"),
            ([], False, "none"),
        ):
            with self.subTest(paths=paths, land=land):
                scope = planner.plan(self.packages, paths, land=land)
                self.assertEqual(scope["macos_lint_crates_csv"], expected)
                self.assertEqual(scope["run_macos_lint"], expected != "none")

    def test_native_tests_can_run_without_clippy(self):
        del self.packages["crates/ardia-app"]
        scope = planner.plan(self.packages, ["crates/ardia-ui/src/window_mac.rs"])
        self.assertTrue(scope["run_macos"])
        self.assertFalse(scope["run_macos_lint"])
        self.assertEqual(scope["macos_lint_crates_csv"], "none")


if __name__ == "__main__":
    unittest.main()
