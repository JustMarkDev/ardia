import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
REPO = ROOT.parents[5]
SCENARIOS = TESTS / "load_signals" / "scenarios.cc"
CORE = REPO / "engine/ardiacore/src/ardia/core"
LINUX = REPO / "engine/ardiacore-linux/src/ardia/linux"


def body(text, signature):
    start = text.index(signature)
    open_brace = text.index("{", start + len(signature) - 1)
    depth = 0
    for at in range(open_brace, len(text)):
        if text[at] == "{":
            depth += 1
        elif text[at] == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace:at + 1]
    raise AssertionError(f"{signature} never closes")


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class LoadSignalsScenarioTests(unittest.TestCase):
    def test_subframe_loads_stay_quiet_and_top_frame_loads_still_show(self):
        with tempfile.TemporaryDirectory(prefix="ardia-load-signals-") as directory:
            executable = pathlib.Path(directory) / "load_signals"
            build = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g",
                "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-fno-omit-frame-pointer",
                "-I", str(ROOT.parents[2]), str(SCENARIOS), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("load signals scenarios passed", result.stdout)


class MacTabBridgeWiringTests(unittest.TestCase):
    def setUp(self):
        self.bridge = (CORE / "ac_tab_bridge_navigation.mm").read_text()
        self.tab = (CORE / "ardiacore_tab.mm").read_text()
        self.delegate = (CORE / "ac_web_contents_delegate.mm").read_text()
        self.header = (CORE / "ac_browser.h").read_text()

    def test_the_tab_reports_chrome_throbber_loading_not_subframe_loading(self):
        loading = body(self.tab, "- (BOOL)loading {")
        self.assertIn("ShouldShowLoadingUI()", loading)
        self.assertNotIn("IsLoading()", loading)
        sync = body(self.bridge, "void TabBridge::SyncLoadingUi() {")
        self.assertIn("load_signals_.NoteLoadingUi(contents->ShouldShowLoadingUI())", sync)
        self.assertIn("@selector(tabDidChangeLoading:)", sync)
        progress = body(self.bridge, "void TabBridge::LoadProgressChanged(")
        self.assertEqual(self.bridge.count("@selector(tabDidChangeLoading:)"),
                         sync.count("@selector(tabDidChangeLoading:)") + progress.count("@selector(tabDidChangeLoading:)"),
                         "only SyncLoadingUi and a progress tick notify a loading change")
        self.assertIn("if (alive && step.loading_changed) {", progress)
        for signature in ("void TabBridge::DidStartLoading() {", "void TabBridge::DidStopLoading() {"):
            self.assertIn("SyncLoadingUi();", body(self.bridge, signature))

    def test_a_bridge_made_mid_load_starts_from_the_live_loading_ui(self):
        made = body((CORE / "ac_tab_bridge.mm").read_text(), "TabBridge::TabBridge(content::WebContents* contents)")
        self.assertIn("load_signals_.NoteLoadingUi(contents->ShouldShowLoadingUI());", made)

    def test_chrome_promoting_or_demoting_the_loading_ui_reaches_the_tab(self):
        changed = body(self.delegate, "void ACWebContentsDelegate::LoadingStateChanged(")
        self.assertIn("BrowserWebContentsDelegate::LoadingStateChanged(source, should_show_loading_ui);", changed)
        self.assertIn("bridge->SyncLoadingUi();", changed)
        self.assertIn("void LoadingStateChanged(content::WebContents* source,", self.header)
        started = body(self.bridge, "void TabBridge::DidStartNavigation(")
        self.assertRegex(started, r"if \(alive && handle->IsInPrimaryMainFrame\(\)\) \{\s*SyncLoadingUi\(\);")

    def test_progress_only_moves_while_the_loading_ui_shows(self):
        progress = body(self.bridge, "void TabBridge::LoadProgressChanged(")
        self.assertIn("load_signals_.NoteProgressTick(\n      progress, web_contents()->ShouldShowLoadingUI());", progress)
        self.assertEqual(self.bridge.count("@selector(tabDidChangeProgress:)"), 2)
        final = progress.index("if (step.progress && step.progress_before_loading) {")
        loading = progress.index("if (alive && step.loading_changed) {")
        later = progress.index("if (alive && step.progress && !step.progress_before_loading) {")
        self.assertLess(final, loading)
        self.assertLess(loading, later)
        getter = body(self.tab, "- (double)progress {")
        self.assertIn("ardia::LoadSignals::Sanitized(_contents->GetLoadProgress())", getter)

    def test_only_primary_main_frame_navigations_change_the_url(self):
        finished = body(self.bridge, "void TabBridge::DidFinishNavigation(")
        self.assertEqual(self.bridge.count("@selector(tabDidChangeURL:)"), 1)
        self.assertRegex(finished, r"if \(handle->IsInPrimaryMainFrame\(\)\) \{\s*\[tab_ notify:@selector\(tabDidChangeURL:\)\];")

    def test_subframe_commits_report_history_only_when_it_changes(self):
        committed = body(self.bridge, "void TabBridge::NavigationEntryCommitted(")
        self.assertRegex(committed, r"if \(load_details\.is_main_frame\) \{\s*NotifyHistory\(\);\s*\} else \{\s*NotifyHistoryIfChanged\(\);\s*\}")
        if_changed = body(self.bridge, "void TabBridge::NotifyHistoryIfChanged() {")
        self.assertRegex(if_changed, r"if \(load_signals_\.NoteHistory\(controller\.CanGoBack\(\),\s*controller\.CanGoForward\(\)\)\) \{")
        always = body(self.bridge, "void TabBridge::NotifyHistory() {")
        self.assertIn("load_signals_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());", always)
        for signature in ("void TabBridge::NavigationListPruned(", "void TabBridge::NavigationEntriesDeleted() {"):
            self.assertIn("NotifyHistory();", body(self.bridge, signature))
        self.assertEqual(
            len(re.findall(r"\[tab_ notify:@selector\(tabDidChangeNavigationState:\)\]", self.bridge)), 2,
            "only NotifyHistory and NotifyHistoryIfChanged notify history")


class LinuxTabBindingWiringTests(unittest.TestCase):
    def setUp(self):
        self.host = (LINUX / "ac_linux_host.cc").read_text()
        self.app_host = (LINUX / "ac_linux_app_host.cc").read_text()
        self.desktop_observer = (
            LINUX.parents[3] / "ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc"
        ).read_text()

    def test_navigation_reports_chrome_throbber_loading(self):
        navigation = body(self.host, "base::DictValue TabBinding::Navigation() const {")
        self.assertIn("const bool shows_loading_ui = contents_->ShouldShowLoadingUI();", navigation)
        self.assertIn('.Set("isLoading", shows_loading_ui)', navigation)
        self.assertNotIn("IsLoading()", navigation)
        self.assertIn("reported_.NoteLoadingUi(shows_loading_ui);", navigation)
        self.assertIn("reported_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());", navigation)
        rebind = body(self.host, "void TabBinding::Rebind(")
        self.assertIn("reported_ = ardia::LoadSignals();", rebind)

    def test_subframe_load_edges_report_only_real_changes(self):
        self.assertIn("void TabBinding::DidStartLoading() { ReportLoadingChange(); }", self.host)
        self.assertIn("void TabBinding::DidStopLoading() { ReportLoadingChange(); }", self.host)
        change = body(self.host, "void TabBinding::ReportLoadingChange() {")
        self.assertIn("if (loading_changed || history_changed) ReportNavigation();", change)
        started = body(self.host, "void TabBinding::DidStartNavigation(")
        self.assertLess(started.index("ReportLoadingChange();"), started.index("discard_reported"))

    def test_progress_ticks_carry_loading_changes(self):
        progress = body(self.host, "void TabBinding::LoadProgressChanged(")
        self.assertIn("reported_.NoteProgressTick(progress, contents_->ShouldShowLoadingUI());", progress)
        self.assertIn("if (step.loading_changed) ReportNavigation();", progress)
        self.assertIn("using AppTabObserver = ardia::desktop::DesktopTabObserver;", self.app_host)
        app_progress = body(self.desktop_observer, "void DesktopTabObserver::LoadProgressChanged(")
        self.assertIn("load_signals_.NoteProgressTick(\n      progress, web_contents()->ShouldShowLoadingUI());", app_progress)
        self.assertRegex(app_progress, r"if \(step\.loading_changed\) \{\s*SendNavigation\(\);\s*\}")
        for signature in ("void DesktopTabObserver::DidStartLoading() {", "void DesktopTabObserver::DidStopLoading() {"):
            self.assertIn("NoteLoadingChange();", body(self.desktop_observer, signature))

    def test_subframes_never_report_urls_and_only_report_changed_history(self):
        finished = body(self.host, "void TabBinding::DidFinishNavigation(")
        self.assertRegex(finished, r"^\{\s*if \(!handle->IsInPrimaryMainFrame\(\)\) \{\s*if \(handle->HasCommitted\(\)\) ReportLoadingChange\(\);\s*return;\s*\}")
        app_finished = body(self.desktop_observer, "void DesktopTabObserver::DidFinishNavigation(")
        self.assertRegex(app_finished, r"if \(!handle->IsInPrimaryMainFrame\(\)\) \{\s*if \(handle->HasCommitted\(\)\) \{\s*NoteHistoryChange\(\);\s*\}\s*return;\s*\}")


if __name__ == "__main__":
    unittest.main()
