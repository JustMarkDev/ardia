import importlib.util
from pathlib import Path
import json
import re
import subprocess
import sys
import tempfile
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

    def test_only_warm_app_scopes_use_the_clippy_feature_unifier(self):
        packages = planner.cargo_packages()
        full = planner.plan(packages, [], full=True)
        for platform, path, scoped in (
            ("macos", "crates/ardia-webkit/src/lib.rs", "macos_lint_crates_csv"),
            ("linux", "crates/ardia-app/src/lib.rs", "crates_csv"),
            ("windows", "crates/ardia-app/src/windows/view.rs", "windows_lint_crates_csv"),
        ):
            warm = f"warm_{platform}_lint_crates_csv"
            partial = planner.plan(packages, [path], land=True)
            self.assertIn("ardia-app", partial[scoped].split(","))
            self.assertEqual(partial[warm], partial[scoped] + ",ardia-test-features")
            self.assertEqual(full[warm], full[scoped])
            self.assertEqual(planner.plan(packages, [])[warm], "none")
        self.assertEqual(planner.warm_lint_crates_csv({"ardia-hotpatch"}, "all"), "all")

    def test_planner_changes_run_only_the_planner_and_preserve_mixed_scopes(self):
        paths = ["scripts/ci/gpui-plan.py", "scripts/ci/gpui-plan.test.py", "scripts/ci/gpui-tests.test.py"]
        for other in ([], ["crates/ardia-app/src/view_mac.rs"]):
            self.assertEqual(planner.plan(self.packages, paths + other), planner.plan(self.packages, other))
        for runtime in ("gpui-tests.py", "gpui-cache-times.py"):
            self.assertTrue(planner.plan(self.packages, [f"scripts/ci/{runtime}"])["full"])
        for extra in ([], ["crates/ardia-app/src/lib.rs"]):
            rustdoc = planner.plan(self.packages, ["scripts/ci/gpui-rustdoc.rs", *extra])
            self.assertFalse(rustdoc["full"])
            self.assertTrue(rustdoc["run_linux_portable"] and rustdoc["run_windows_tests"])
            self.assertFalse(rustdoc["run_macos"] or rustdoc["run_macos_lint"] or rustdoc["run_macos_bundle"])
            self.assertFalse(rustdoc["run_windows_lint"] or rustdoc["run_linux_os"])
            self.assertEqual(rustdoc["linux_crates_csv"].split(","), sorted(p["name"] for p in self.packages.values()))
            self.assertEqual(rustdoc["windows_test_crates_csv"].split(","), sorted(p["name"] for p in self.packages.values()))

    def test_proofs_and_markdown_do_not_trigger_macos_builds_or_visual_tests(self):
        for path in (
            "crates/ardia-ui/proofs/src/lib.rs",
            "crates/ardia-ui/proofs/Cargo.toml",
            "crates/ardia-ui/README.md",
            "crates/ardia-engine/proofs/Cargo.toml",
            "crates/ardia-engine/src/macos/README.md",
            "third_party/gpui/gpui/README.md",
        ):
            for land in (False, True):
                scope = planner.plan(self.packages, [path], land=land)
                self.assertFalse(scope["run_macos"], (path, land))
                self.assertFalse(scope["run_macos_lint"], (path, land))
                self.assertFalse(scope["macos_visual"], (path, land))
        mixed = planner.plan(self.packages, ["crates/ardia-app/src/view_mac.rs", "crates/ardia-ui/proofs/src/lib.rs"], land=True)
        self.assertTrue(mixed["run_macos"])
        self.assertFalse(mixed["macos_visual"])

    def test_linux_draws_the_reference_images_for_every_shared_ui_change(self):
        for path in ("crates/ardia-ui/src/sidebar/mod.rs", "crates/ardia-theme/src/lib.rs", "crates/ardia-ui/tests/shots/golden.rs"):
            self.assertTrue(planner.plan(self.packages, [path])["linux_visual"], path)
        self.assertFalse(planner.plan(self.packages, ["crates/ardia-app/src/view_mac.rs"])["linux_visual"])

    def test_only_desktop_assets_select_macos_or_bundle(self):
        for path in ("apps/iphone/View.swift", "apps/phone/View.mm", "apps/iphone/App.xcassets/icon.png",
                     "packages/phone/resources/file", "apps/site/icons/test.svg", "apps/iphone/app.icns"):
            scope = planner.plan(self.packages, [path], land=True)
            self.assertFalse(scope["run_macos"] or scope["run_macos_bundle"], path)
        for path in ("engine/chromium/app.icns", "third_party/gpui/resources/file", "crates/ardia-app/icons/file",
                     "engine/chromium/src/components/resources/product_logo.png", "crates/ardia-app/swift/View.swift"):
            self.assertTrue(planner.plan(self.packages, [path], land=True)["run_macos_bundle"], path)

    def test_package_builds_ignore_test_and_mac_inputs_but_keep_production_sources(self):
        for platform in ("windows", "linux"):
            paths = ["crates/ardia-app-host/tests/fake_engine/main.rs", "crates/ardia-engine/src/tests.rs",
                     f"crates/ardia-engine/src/{platform}_tests.rs", "engine/ardiacore-linux/tests/test.py",
                     "crates/ardia-engine/src/macos/bridge.mm", "engine/Panel.swift", "engine/View.mm"]
            self.assertEqual(planner.package_cfg_candidates(platform, paths), [])
            self.assertFalse(planner.package_depth(platform, paths)["build"])
            self.assertTrue(planner.package_depth(platform, paths + ["crates/ardia-engine/src/lib.rs"])["build"])
            linux = ["engine/ardiacore-linux/src/view.cc"]
            self.assertEqual(planner.package_depth(platform, linux)["full"], platform == "linux")

    def test_every_scripts_lib_helper_a_package_workflow_triggers_on_is_a_package_build_input(self):
        for platform in ("linux", "windows"):
            workflow = (planner.ROOT / f".github/workflows/{platform}.yml").read_text()
            triggers = workflow.split("\n  push:")[0]
            helpers = re.findall(r'^ +- "(scripts/lib/[^"*]+)"$', triggers, re.MULTILINE)
            self.assertIn("scripts/lib/instance.mjs", helpers, platform)
            for helper in helpers:
                self.assertTrue(planner.package_depth(platform, [helper])["build"], f"{platform}: {helper}")
        self.assertTrue(planner.package_depth("linux", ["scripts/lib/cargo-path.sh"])["build"])

    def test_engine_service_registration_is_a_shared_build_input(self):
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "scripts/ci/gpui-plan.py"
            script.parent.mkdir(parents=True)
            script.write_bytes(Path(planner.__file__).read_bytes())
            path = "engine/chromium/src/chrome/browser/ardia/service.mm"
            source = Path(directory) / path
            source.parent.mkdir(parents=True)
            subprocess.run(["git", "init", "-q"], cwd=directory, check=True)
            for line in ("one", "two", "AC_ENGINE_CALL(ac_service)"):
                source.write_text(line + "\n")
                subprocess.run(["git", "add", "."], cwd=directory, check=True)
                subprocess.run(["git", "-c", "user.name=test", "-c", "user.email=t@example.com",
                                "commit", "--no-gpg-sign", "-qm", line], cwd=directory, check=True)
                if line != "one":
                    depth = subprocess.check_output([sys.executable, "-IB", script, "--package", "windows", "--base", "HEAD^"])
                    self.assertEqual(json.loads(depth)["full"], line.startswith("AC_"))

    def test_full_scope_lints_only_native_clippy_crates(self):
        scope = planner.plan(planner.cargo_packages(), [], full=True)
        self.assertTrue(scope["run_macos_lint"])
        self.assertEqual(scope["macos_lint_crates_csv"], "ardia-app,ardia-engine,ardia-hotpatch,ardia-webkit")

    def test_mixed_local_file_change_keeps_native_inventory_and_warm_features(self):
        packages = planner.cargo_packages()
        portable = "crates/ardia-omnibox/src/local_file.rs"
        native = "crates/ardia-app/src/shared_folders/macos.rs"
        for land in (False, True):
            scope = planner.plan(packages, [portable, native], changes={native: {"macos"}}, land=land)
            self.assertTrue(scope["run_linux_portable"] and scope["run_macos"])
            self.assertFalse(scope["macos_all_tests"])
            self.assertEqual(scope["macos_lint_crates_csv"], "ardia-app")
            self.assertEqual(scope["warm_macos_lint_crates_csv"], "ardia-app,ardia-test-features")
            unified = scope["macos_unify_crates_csv"].split(",")
            self.assertIn("ardia-app", unified)
            self.assertIn("gpui_macos", unified)
            self.assertNotIn("ardia-omnibox", unified)
            self.assertIn("ardia-omnibox", scope["linux_crates_csv"].split(","))
            self.assertEqual(scope["macos_crates_csv"].split(","), [
                "ardia-app", "ardia-browsing-core", "ardia-dev-dylib", "ardia-import-readers",
                "ardia-omnibox", "ardia-state", "ardia-sync", "ardia-ui", "ardia-webkit",
            ])

    def test_macos_inputs_follow_cfg_land_workspace_and_standalone_runs(self):
        native = "crates/ardia-app/src/view_mac.rs"
        engine = "crates/ardia-engine/src/lib.rs"
        for path in (engine, "crates/ardia-webkit/src/lib.rs", "crates/ardia-ui/src/lib.rs"):
            paths = [native, path]
            for changes, land, included in (({}, False, False), ({path: {"macos"}}, False, True),
                                            ({}, True, True), ({path: {"windows"}}, True, False)):
                scope = planner.plan(self.packages, paths, changes=changes, land=land)
                self.assertEqual(path.split("/")[1] in scope["macos_unify_crates_csv"].split(","), included)
                self.assertIn("ardia-app", scope["macos_unify_crates_csv"].split(","))
        for paths, full in (([native], False), ([native, engine], True), (["Cargo.toml"], False)):
            scope = planner.plan(self.packages, paths, full=full)
            self.assertFalse(scope["macos_all_tests"])
            self.assertIn("ardia-app", scope["macos_crates_csv"].split(","))
            if scope["full"]:
                self.assertEqual(scope["macos_crates_csv"].split(","), sorted(p["name"] for p in self.packages.values()))

    def test_macos_only_native_edits_stay_focused_without_running_portable_tests(self):
        packages = planner.cargo_packages()
        for path in (
            "crates/ardia-engine/src/macos/ArdiaPiPController+Placement.mm",
            "crates/ardia-app/src/view_mac.rs",
            "crates/ardia-platform/src/macos/mod.rs",
        ):
            with self.subTest(path=path):
                scope = planner.plan(packages, [path])
                self.assertTrue(scope["run_macos"])
                self.assertFalse(scope["run_linux_portable"])
                self.assertFalse(scope["macos_all_tests"])

    def test_macos_only_builds_the_host_for_direct_stub_edits(self):
        packages = planner.cargo_packages()
        stub = "crates/ardia-app-host/src/unsupported.rs"
        for paths in ([], ["crates/ardia-app/src/view_mac.rs"], ["crates/ardia-ui/src/lib.rs"],
                      ["third_party/gpui/gpui/src/lib.rs"], [stub], [stub, "crates/ardia-ui/src/lib.rs"]):
            with self.subTest(paths=paths):
                scope = planner.plan(packages, paths, full=not paths, land=True)
                self.assertTrue(scope["run_macos"])
                for key in ("macos_crates_csv", "macos_unify_crates_csv"):
                    names = scope[key].split(",")
                    self.assertEqual("ardia-app-host" in names, stub in paths)
                    if stub not in paths:
                        self.assertIn("ardia-app", names)

    def test_non_macos_scopes_keep_the_host_and_skip_the_dev_dylib(self):
        scope = planner.plan(planner.cargo_packages(), [], full=True)
        self.assertIn("ardia-dev-dylib", scope["macos_crates_csv"].split(","))
        for key in ("linux_crates_csv", "linux_unify_crates_csv", "windows_test_crates_csv",
                    "windows_unify_crates_csv", "windows_lint_crates_csv", "crates_csv", "main_lint_crates_csv"):
            self.assertIn("ardia-app-host", scope[key].split(","), key)
            self.assertNotIn("ardia-dev-dylib", scope[key].split(","), key)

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

    def test_macos_dispatcher_and_cases_only_select_the_native_app(self):
        for name in ("main.rs", "native_popover_size.rs", "webkit_native.rs"):
            scope = planner.plan(self.packages, [f"crates/ardia-app/tests/macos_harnesses/{name}"])
            self.assertTrue(scope["run_macos"])
            self.assertEqual(scope["macos_crates_csv"], "ardia-app")
            self.assertFalse(scope["run_linux_portable"] or scope["run_linux_os"])
            self.assertFalse(scope["run_windows_lint"] or scope["run_windows_tests"])

    def test_native_tests_can_run_without_clippy(self):
        del self.packages["crates/ardia-app"]
        scope = planner.plan(self.packages, ["crates/ardia-ui/src/window_mac.rs"])
        self.assertTrue(scope["run_macos"])
        self.assertFalse(scope["run_macos_lint"])
        self.assertEqual(scope["macos_lint_crates_csv"], "none")

    def test_non_gpui_paths_never_leak_into_shared_or_fallback_builds(self):
        packages = planner.cargo_packages()
        non_gpui = [
            "packages/ardiacore/prebuilt-engines-mac.tsv",
            "packages/ardiacore/prebuilt-engines-linux.tsv",
            "packages/ardiacore/prebuilt-engines-windows.tsv",
            "README.md",
            "spec/dia-spec.md",
            ".agents/guides/gpui.md",
            "apps/iphone/Ardia/App.swift",
            "apps/site/src/pages/index.astro",
            "scripts/windows/make-installer.ps1",
            "scripts/windows/engine/accepted-patches.txt",
            "scripts/linux/build-gpui.sh",
            "scripts/ci/metal-inputs.test.py",
        ]
        empty = planner.plan(packages, non_gpui)
        self.assertFalse(empty["full"])
        for flag in ("run_lint", "run_linux_clippy", "run_linux_portable", "run_linux_os",
                     "run_macos", "run_macos_lint", "run_macos_bundle", "run_windows_lint", "run_windows_tests"):
            self.assertFalse(empty[flag], flag)
        self.assertEqual(empty["crates"], [])
        self.assertEqual(empty["windows_tests"], "none")

        mac_plus_docs = planner.plan(packages, ["crates/ardia-app/src/view_mac.rs", "README.md", "apps/iphone/Ardia/App.swift"])
        self.assertTrue(mac_plus_docs["run_macos"] and mac_plus_docs["run_macos_lint"] and mac_plus_docs["run_lint"])
        self.assertFalse(mac_plus_docs["run_linux_portable"] or mac_plus_docs["run_linux_clippy"] or mac_plus_docs["run_windows_tests"])
        self.assertEqual(mac_plus_docs["crates"], ["ardia-app", "ardia-app-host"])

        win_plus_docs = planner.plan(packages, ["crates/ardia-app/src/windows/view.rs", "README.md", "spec/dia-spec.md"])
        self.assertTrue(win_plus_docs["run_windows_tests"] and win_plus_docs["run_windows_lint"] and win_plus_docs["run_lint"])
        self.assertFalse(win_plus_docs["run_linux_portable"] or win_plus_docs["run_linux_clippy"] or win_plus_docs["run_macos"])

    def test_lint_and_windows_action_files_do_not_trigger_full_three_os_builds(self):
        packages = planner.cargo_packages()
        for path in ("rustfmt.toml", "tools/lint-rules/sample.yml", "sgconfig.yml",
                     "scripts/lint-patterns.sh", "scripts/lint-render-reach.mjs"):
            scope = planner.plan(packages, [path])
            self.assertFalse(scope["full"], path)
            self.assertTrue(scope["run_lint"], path)
            self.assertFalse(scope["run_linux_clippy"], path)
            for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_lint",
                         "run_macos_bundle", "run_windows_lint", "run_windows_tests"):
                self.assertFalse(scope[flag], (path, flag))

        clippy = planner.plan(packages, ["clippy.toml"])
        self.assertFalse(clippy["full"])
        self.assertTrue(clippy["run_lint"] and clippy["run_linux_clippy"])
        self.assertTrue(clippy["run_macos_lint"] and clippy["run_windows_lint"])
        self.assertEqual(clippy["crates_csv"], clippy["main_lint_crates_csv"])
        self.assertEqual(clippy["macos_lint_crates_csv"], clippy["main_macos_lint_crates_csv"])
        self.assertEqual(clippy["windows_lint_crates_csv"], clippy["main_lint_crates_csv"])
        for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_bundle", "run_windows_tests"):
            self.assertFalse(clippy[flag], flag)

        for path in ("rustfmt.toml", "tools/lint-rules/sample.yml", "sgconfig.yml",
                     "scripts/lint-patterns.sh", "scripts/lint-render-reach.mjs"):
            pushed = planner.plan(packages, [path], land=True)
            self.assertFalse(pushed["full"], path)
            self.assertTrue(pushed["run_lint"], path)
            self.assertFalse(pushed["run_linux_clippy"], path)
            for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_lint",
                         "run_macos_bundle", "run_windows_lint", "run_windows_tests"):
                self.assertFalse(pushed[flag], (path, flag))

        pushed_clippy = planner.plan(packages, ["clippy.toml"], land=True)
        self.assertFalse(pushed_clippy["full"])
        self.assertTrue(pushed_clippy["run_lint"] and pushed_clippy["run_linux_clippy"])
        self.assertTrue(pushed_clippy["run_macos_lint"] and pushed_clippy["run_windows_lint"])
        for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_bundle", "run_windows_tests"):
            self.assertFalse(pushed_clippy[flag], flag)

        for path in ("scripts/gpui-checks.sh", "scripts/lib/runtime-shaders.sh"):
            pr_checks = planner.plan(packages, [path])
            self.assertFalse(pr_checks["full"], path)
            self.assertTrue(pr_checks["run_lint"] and pr_checks["run_linux_clippy"] and pr_checks["run_macos_lint"], path)
            self.assertEqual(pr_checks["crates_csv"], pr_checks["main_lint_crates_csv"], path)
            self.assertEqual(pr_checks["macos_lint_crates_csv"], pr_checks["main_macos_lint_crates_csv"], path)
            for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_bundle",
                         "run_windows_lint", "run_windows_tests"):
                self.assertFalse(pr_checks[flag], (path, flag))

            land_checks = planner.plan(packages, [path], land=True)
            self.assertFalse(land_checks["full"], path)
            self.assertTrue(
                land_checks["run_lint"] and land_checks["run_linux_clippy"]
                and land_checks["run_macos_lint"] and land_checks["run_macos_bundle"],
                path,
            )
            for flag in ("run_linux_portable", "run_linux_os", "run_macos",
                         "run_windows_lint", "run_windows_tests"):
                self.assertFalse(land_checks[flag], (path, flag))

        mixed_checks = planner.plan(packages, ["scripts/gpui-checks.sh", "crates/ardia-state/src/lib.rs"])
        self.assertFalse(mixed_checks["full"])
        self.assertTrue(
            mixed_checks["run_lint"] and mixed_checks["run_linux_clippy"]
            and mixed_checks["run_linux_portable"] and mixed_checks["run_macos_lint"],
        )
        self.assertEqual(mixed_checks["crates_csv"], mixed_checks["main_lint_crates_csv"])
        self.assertEqual(mixed_checks["macos_lint_crates_csv"], mixed_checks["main_macos_lint_crates_csv"])
        self.assertIn("ardia-state", mixed_checks["linux_crates_csv"].split(","))
        for flag in ("run_linux_os", "run_macos", "run_macos_bundle", "run_windows_lint", "run_windows_tests"):
            self.assertFalse(mixed_checks[flag], flag)

        for path in (
            "scripts/build-gpui-macos.test.mjs",
            "scripts/build-gpui-macos-engine-fallback.test.mjs",
            "scripts/release/gpui-archive.sh",
            "scripts/release/gpui-archive.test.mjs",
            "scripts/release/gpui-premain-dylibs.test.mjs",
            "scripts/release/gpui-smoke.test.mjs",
            "scripts/release/gpui-update-carryover.test.mjs",
            "scripts/ci/linux-fixture-scope.mjs",
            "scripts/ci/linux-fixture-scope.test.mjs",
            ".github/workflows/agent-check.yml",
            "scripts/ci/gpui-film-tools.sh",
        ):
            self.assertFalse(planner.is_gpui_input(packages, path), path)
            unrelated = planner.plan(packages, [path], land=True)
            for flag in ("run_lint", "run_linux_clippy", "run_linux_portable", "run_linux_os",
                         "run_macos", "run_macos_lint", "run_macos_bundle",
                         "run_windows_lint", "run_windows_tests"):
                self.assertFalse(unrelated[flag], (path, flag))

        premain_pr = planner.plan(packages, ["scripts/release/gpui-premain-dylibs.mjs"])
        for flag in ("run_lint", "run_linux_clippy", "run_linux_portable", "run_linux_os",
                     "run_macos", "run_macos_lint", "run_macos_bundle",
                     "run_windows_lint", "run_windows_tests"):
            self.assertFalse(premain_pr[flag], flag)

        premain = planner.plan(packages, ["scripts/release/gpui-premain-dylibs.mjs"], land=True)
        self.assertTrue(premain["run_macos_bundle"])
        for flag in ("run_lint", "run_linux_clippy", "run_linux_portable", "run_linux_os",
                     "run_macos", "run_macos_lint", "run_windows_lint", "run_windows_tests"):
            self.assertFalse(premain[flag], flag)

        for helper in ("scripts/lib/current-copy.sh", "scripts/agent/deadline"):
            helper_pr = planner.plan(packages, [helper])
            self.assertTrue(helper_pr["run_lint"] and helper_pr["run_linux_clippy"] and helper_pr["run_macos_lint"])
            for flag in ("run_linux_portable", "run_linux_os", "run_macos", "run_macos_bundle",
                         "run_windows_lint", "run_windows_tests"):
                self.assertFalse(helper_pr[flag], (helper, flag))
            helper_land = planner.plan(packages, [helper], land=True)
            self.assertTrue(helper_land["run_macos_bundle"], helper)
            for flag in ("run_linux_portable", "run_linux_os", "run_macos",
                         "run_windows_lint", "run_windows_tests"):
                self.assertFalse(helper_land[flag], (helper, flag))

        node24 = planner.plan(packages, ["scripts/ci/linux-node24.sh"])
        self.assertTrue(node24["run_linux_portable"] and node24["run_linux_os"])
        for flag in ("run_macos", "run_macos_lint", "run_macos_bundle", "run_windows_lint", "run_windows_tests"):
            self.assertFalse(node24[flag], flag)

        non_mac_with_rule = planner.plan(
            packages,
            ["crates/ardia-app/src/hosted_desktop/mod.rs", "tools/lint-rules/rules/drain-without-watchdog.yml"],
            changes={"crates/ardia-app/src/hosted_desktop/mod.rs": {"linux", "windows"}},
            land=True,
        )
        self.assertFalse(non_mac_with_rule["full"])
        self.assertTrue(non_mac_with_rule["run_lint"] and non_mac_with_rule["run_linux_portable"] and non_mac_with_rule["run_linux_os"])
        self.assertTrue(non_mac_with_rule["run_windows_lint"] and non_mac_with_rule["run_windows_tests"])
        for flag in ("run_macos", "run_macos_lint", "run_macos_bundle", "macos_attached", "macos_visual"):
            self.assertFalse(non_mac_with_rule[flag], flag)

        import io
        import json
        import os
        from contextlib import redirect_stdout
        from unittest.mock import patch

        buf = io.StringIO()
        with patch.object(planner, "base_commit_exists", return_value=True), \
                patch.object(planner, "cargo_packages", return_value=packages), \
                patch.object(planner.subprocess, "check_output", return_value=b"tools/lint-rules/rules/sample.yml\0"), \
                patch.object(planner, "code_analysis", return_value=({}, {})), \
                patch.dict(os.environ, {"GITHUB_EVENT_NAME": "push"}, clear=False), \
                patch.object(sys, "argv", ["gpui-plan.py", "--base", "deadbeef", "--land", "--push"]), \
                redirect_stdout(buf):
            planner.main()
        pushed_cli = json.loads(buf.getvalue())
        self.assertFalse(pushed_cli["full"])
        self.assertTrue(pushed_cli["run_lint"])
        self.assertFalse(pushed_cli["run_macos"] or pushed_cli["run_windows_tests"] or pushed_cli["run_linux_portable"])

        for path in (".github/actions/rust-env/windows/zstd", ".github/actions/rust-env/windows-cache.sh",
                     ".github/actions/rust-cache-save/windows/zstd"):
            scope = planner.plan(packages, [path])
            self.assertFalse(scope["full"], path)
            self.assertTrue(scope["run_windows_tests"] and scope["run_windows_lint"], path)
            self.assertFalse(scope["run_linux_portable"] or scope["run_macos"], path)

    def test_package_ignored_and_linux_ardiacore_narrowing(self):
        for path in ("crates/ardia-engine/README.md", "crates/ardia-engine/proofs/src/lib.rs",
                     "scripts/linux/smoke.test.mjs", "scripts/windows/check.test.ps1",
                     "scripts/linux/test_package.py", "test_top.py"):
            for platform in ("linux", "windows"):
                self.assertFalse(planner.package_depth(platform, [path])["build"], (platform, path))
        for path in ("packages/ardiacore/prebuilt-engines-mac.tsv", "packages/ardiacore/prebuilt-engines-windows.tsv",
                     "packages/ardiacore/README.md"):
            self.assertFalse(planner.package_depth("linux", [path])["build"], path)
        for path in ("packages/ardiacore/prebuilt-engines-linux.tsv",
                     "packages/ardiacore/prebuilt-engines-linux-arm64.tsv",
                     "packages/ardiacore/scripts/fetch-engine.sh"):
            self.assertTrue(planner.package_depth("linux", [path])["build"], path)


    def test_single_os_module_files_stay_isolated_from_other_platforms(self):
        packages = planner.cargo_packages()
        mac_file = "crates/ardia-app/src/folder_watch/macos.rs"
        win_file = "crates/ardia-app/src/folder_watch/windows.rs"
        win_ui = "crates/ardia-ui/src/platform/windows.rs"
        mac_scope = planner.plan(
            packages, [mac_file], changes={mac_file: {"macos"}}, file_only={mac_file: "macos"},
        )
        self.assertTrue(mac_scope["run_macos"])
        self.assertFalse(mac_scope["run_linux_portable"] or mac_scope["run_linux_clippy"] or mac_scope["run_linux_os"])
        self.assertFalse(mac_scope["run_windows_tests"] or mac_scope["run_windows_lint"])
        self.assertFalse(mac_scope["macos_all_tests"])

        win_scope = planner.plan(
            packages, [win_file], changes={win_file: {"windows"}}, file_only={win_file: "windows"},
        )
        self.assertTrue(win_scope["run_windows_tests"] and win_scope["run_windows_lint"])
        self.assertFalse(win_scope["run_linux_portable"] or win_scope["run_linux_clippy"] or win_scope["run_macos"])

        mixed = planner.plan(
            packages,
            [win_ui, "crates/ardia-app/src/view_mac.rs"],
            changes={win_ui: {"windows"}},
            file_only={win_ui: "windows"},
        )
        self.assertTrue(mixed["run_macos"] and mixed["run_windows_tests"])
        self.assertFalse(mixed["run_linux_portable"])
        self.assertFalse(mixed["macos_visual"])
        self.assertEqual(mixed["macos_crates_csv"], "ardia-app")

    def test_code_analysis_promotes_only_strict_single_os_modules(self):
        import subprocess
        import tempfile
        from pathlib import Path
        from unittest.mock import patch

        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            git = lambda *args: subprocess.check_output(["git", "-c", "commit.gpgsign=false", *args], cwd=repo, text=True).strip()
            git("init", "-q")
            git("config", "user.email", "ci@example.com")
            git("config", "user.name", "CI")
            (repo / "crates/demo/src").mkdir(parents=True)
            (repo / "crates/demo/Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n')
            (repo / "crates/demo/src/lib.rs").write_text(
                '#[cfg(target_os = "macos")]\nmod macos;\n'
                '#[cfg(any(target_os = "macos", test))]\nmod shared_test;\n'
                '#[cfg(unix)]\nmod unix_only;\n'
                'mod moved;\n'
                'mod nested_inner;\n'
                'mod leading_inner;\n'
            )
            for name in ("macos.rs", "shared_test.rs", "unix_only.rs", "moved.rs"):
                (repo / "crates/demo/src" / name).write_text("pub fn v() -> u8 { 1 }\n")
            (repo / "crates/demo/src/nested_inner.rs").write_text(
                'pub fn portable() -> u8 { 1 }\nmod native {\n    #![cfg(target_os = "macos")]\n}\n'
            )
            (repo / "crates/demo/src/leading_inner.rs").write_text(
                '#![allow(dead_code)]\n#![cfg(target_os = "macos")]\npub fn v() -> u8 { 1 }\n'
            )
            git("add", ".")
            git("commit", "-q", "-m", "base")
            base = git("rev-parse", "HEAD")

            (repo / "crates/demo/src/lib.rs").write_text(
                '#[cfg(target_os = "macos")]\nmod macos;\n'
                '#[cfg(any(target_os = "macos", test))]\nmod shared_test;\n'
                '#[cfg(unix)]\nmod unix_only;\n'
                '#[cfg(target_os = "macos")]\nmod moved;\n'
                'mod nested_inner;\n'
                'mod leading_inner;\n'
            )
            for name in ("macos.rs", "shared_test.rs", "unix_only.rs", "moved.rs"):
                (repo / "crates/demo/src" / name).write_text("pub fn v() -> u8 { 2 }\n")
            (repo / "crates/demo/src/nested_inner.rs").write_text(
                'pub fn portable() -> u8 { 2 }\nmod native {\n    #![cfg(target_os = "macos")]\n}\n'
            )
            (repo / "crates/demo/src/leading_inner.rs").write_text(
                '#![allow(dead_code)]\n#![cfg(target_os = "macos")]\npub fn v() -> u8 { 2 }\n'
            )
            git("add", ".")
            git("commit", "-q", "-m", "head")

            paths = [
                f"crates/demo/src/{name}"
                for name in ("macos.rs", "shared_test.rs", "unix_only.rs", "moved.rs", "nested_inner.rs", "leading_inner.rs")
            ]
            with patch.object(planner, "ROOT", repo):
                changes, file_only = planner.code_analysis(base, paths)
            self.assertEqual(
                file_only,
                {"crates/demo/src/macos.rs": "macos", "crates/demo/src/leading_inner.rs": "macos"},
            )
            self.assertEqual(changes["crates/demo/src/macos.rs"], {"macos"})
            self.assertEqual(changes["crates/demo/src/unix_only.rs"], {"linux", "macos"})
            self.assertNotIn("crates/demo/src/nested_inner.rs", changes)


if __name__ == "__main__":
    unittest.main()
