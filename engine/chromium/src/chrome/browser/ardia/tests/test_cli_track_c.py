import pathlib
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
FASTPATHS_STUBS = TESTS / "cli_fastpaths"
TRACK_B_STUBS = TESTS / "cli_agentic_track_b" / "stubs"
TRACK_C_STUBS = TESTS / "cli_track_c"
ARDIACORE = ROOT.parents[4] / "ardiacore" / "src"

@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class CliTrackCTests(unittest.TestCase):
    def run_binary(self, sources, includes, expected_line):
        build_and_run(self, sources, includes, expected_line)

    def test_mojo_snapshot_and_hit_probe_parity_and_fallback(self):
        self.run_binary(
            [
                ROOT / "ac_cli_page_model.cc",
                ROOT / "ac_cli_ref_store.cc",
                ROOT / "ac_cli_page_delta.cc",
                ROOT / "ac_cli_tab_report.cc",
                ROOT / "ac_cli_mojo_snapshot.cc",
                ROOT / "ac_cli_mojo_hit_probe.cc",
                ROOT / "ac_cli_page_reader.cc",
                ROOT / "ac_cli_hit_probe.cc",
                TRACK_C_STUBS / "mojo_snapshot_scenarios.cc",
            ],
            [TRACK_C_STUBS, FASTPATHS_STUBS, TRACK_B_STUBS, ROOT.parents[2]],
            "track c mojo snapshot scenarios passed",
        )

    def test_agent_tab_interceptors_policy_and_host(self):
        self.run_binary(
            [TRACK_C_STUBS / "interceptor_policy_scenarios.cc"],
            [TRACK_C_STUBS, FASTPATHS_STUBS, ARDIACORE, ROOT.parents[2]],
            "track c interceptor scenarios passed",
        )

    def test_mac_close_uses_the_browser_dialog_until_the_user_answers(self):
        delegate = (ARDIACORE / "ardia/core/ac_web_contents_delegate.mm").read_text()
        signature = "ACWebContentsDelegate::GetJavaScriptDialogManager("
        method = ""
        if signature in delegate:
            start = delegate.index(signature)
            method = delegate[start:delegate.index("\n}", start) + 2].replace("ACWebContentsDelegate::", "")
            method = "content::JavaScriptDialogManager* " + method
        with tempfile.TemporaryDirectory() as directory:
            scenario = pathlib.Path(directory) / "close.cc"
            scenario.write_text("""
#include <cassert>
#include <iostream>
namespace content {
struct JavaScriptDialogManager {} agent, browser;
struct WebContents;
}
struct TabBridge {
  bool asking = false;
  bool asking_before_leaving() const { return asking; }
  static TabBridge* FromWebContents(content::WebContents* tab);
};
struct content::WebContents { TabBridge bridge; };
TabBridge* TabBridge::FromWebContents(content::WebContents* tab) { return &tab->bridge; }
namespace javascript_dialogs {
struct TabModalDialogManager {
  static auto* FromWebContents(content::WebContents*) { return &content::browser; }
};
}
struct BrowserWebContentsDelegate {
  auto* GetJavaScriptDialogManager(content::WebContents*) { return &content::agent; }
};
struct ACWebContentsDelegate : BrowserWebContentsDelegate {
""" + method + """
};
int main() {
  ACWebContentsDelegate delegate;
  content::WebContents tab, other;
  auto manager = [&] { return delegate.GetJavaScriptDialogManager(&tab); };
  assert(manager() == &content::agent);
  tab.bridge.asking = true;
  assert(manager() == &content::browser);
  assert(delegate.GetJavaScriptDialogManager(&other) == &content::agent);
  tab.bridge.asking = false;
  assert(manager() == &content::agent);
  std::cout << "close passed";
}
""")
            self.run_binary([scenario], [], "close passed")

    def test_cross_platform_wiring_and_native_hooks(self):
        signals = (ROOT / "ac_cli_page_signals.cc").read_text()
        policy = (ROOT / "ac_cli_token_policy.cc").read_text()
        self.assertNotIn("BUILDFLAG(IS_MAC)", signals)
        self.assertNotIn("BUILDFLAG(IS_MAC)", policy)
        self.assertIn('"Ardia.setLeanMode"', signals)
        self.assertIn('"Ardia.pageScriptId"', signals)

        linux_host = (
            ROOT.parents[4] / "ardiacore-linux" / "src" / "ardia" / "linux" / "ac_linux_host.cc"
        ).read_text()
        gpui_return = linux_host.index("if (ardiacore::StartLinuxAppHost()) return;")
        for hook in (
            "ardia::InstallCliTabInterceptors();",
            "ardiacore::InstallLinuxAgentPermissionPrompts();",
            "g_ardia_will_create_subresource_url_loader_factory =",
            "g_ardia_linux_page_host_binder = &ardiacore::RegisterLinuxPageHostBinder;",
        ):
            self.assertIn(hook, linux_host)
            self.assertLess(linux_host.index(hook), gpui_return)

        perm_calls = (ROOT / "ac_cli_tab_interceptors_calls.cc").read_text()
        for symbol in (
            "AgentDownloadManagerDelegate",
            "DetermineDownloadTarget",
            "DownloadTargetDeterminer::Start",
            "DownloadPathReservationTracker::GetReservedPath",
            "DownloadConfirmationResult::CONTINUE_WITHOUT_CONFIRMATION",
            "ShouldBypassRedirectOpenDownload",
            "IsDangerous()",
            "IsInsecure()",
            "ShouldBlockFile(",
            "CaptureFileChooserBinding",
            "FileChooserFrameAllowed",
            "ScopedAgentPermissionIgnore",
        ):
            self.assertIn(symbol, perm_calls)
        self.assertNotIn("OnPathReserved", perm_calls)

        interceptors_cc = (ROOT / "ac_cli_tab_interceptors.cc").read_text()
        for symbol in (
            "EnsureAgentDownloadDelegate",
            "ResolveTabDownloadTarget",
            "armed_chooser_",
            "primary_nav_epoch_",
            "ShouldFinishFileChooser(",
        ):
            self.assertIn(symbol, interceptors_cc)
        self.assertFalse((ROOT / "ac_cli_tab_interceptors_relocate.h").exists())

        blink_patch = (
            ROOT.parents[4] / "patches" / "chromium-blink-page-snapshot.patch"
        ).read_text()
        self.assertIn('#include "ardia/core/ardia_page_snapshot.h"  // nogncheck', blink_patch)
        mojom_hunk = blink_patch.split(
            "--- a/third_party/blink/public/mojom/widget/platform_widget.mojom", 1
        )[1].split("--- a/", 1)[0]
        self.assertLess(
            mojom_hunk.index('import "ui/base/mojom/menu_source_type.mojom";'),
            mojom_hunk.index("struct ArdiaSnapshotAxNode"),
        )
        snapshot_hdr = (ARDIACORE / "ardia" / "core" / "ardia_page_snapshot.h").read_text()
        self.assertIn("ArdiaNonNull(", snapshot_hdr)
        self.assertIn("target_node->GetDocument().GetPage() != root_frame->GetPage()", snapshot_hdr)


if __name__ == "__main__":
    unittest.main()
