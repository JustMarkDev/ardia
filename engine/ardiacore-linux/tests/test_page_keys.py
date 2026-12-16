from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, LINUX, DESKTOP, run_ok_program

PATCHES = ROOT.parent / 'patches'
PATCH = PATCHES / 'chromium-linux-unhandled-key.patch'
DELEGATE = 'chrome/browser/ui/browser_web_contents_delegate/browser_web_contents_delegate.cc'
CHROMIUM_DELEGATE = '''  return window_->PreHandleKeyboardEvent(event);
}

bool BrowserWebContentsDelegate::HandleKeyboardEvent(
    content::WebContents* source,
    const input::NativeWebKeyboardEvent& event) {
  DevToolsWindow* devtools_window =
      DevToolsWindow::GetInstanceForInspectedWebContents(source);
  return (devtools_window && devtools_window->ForwardKeyboardEvent(event)) ||
         window_->HandleKeyboardEvent(event);
}
'''


class PageKeysTests(unittest.TestCase):
    def test_only_a_plain_or_shifted_escape_key_down_in_a_showing_page_counts(self):
        run_ok_program(self, 'page_keys_test.cc')

    def test_the_event_is_the_one_the_shared_page_handles(self):
        core = (DESKTOP / 'ac_desktop_page_keys.h').read_text()
        self.assertIn('kCommandEvent[] = "command"', core)
        self.assertIn('kEscapeCommand[] = "escape"', core)
        bindings = (REPO / 'crates/ardia-ui/src/keybindings.rs').read_text()
        self.assertIn('KeyBinding::new("escape", Dismiss, Some(BROWSER_CONTEXT))', bindings)
        self.assertIn('fn on_dismiss(&mut self, _: &Dismiss,', (REPO / 'crates/ardia-ui/src/window/browser_window.rs').read_text())

    def test_the_host_reports_it_to_the_tabs_own_page_and_leaves_the_key_to_chromium(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('extern bool (*g_ardia_linux_unhandled_key)(content::WebContents*, const input::NativeWebKeyboardEvent&);', host)
        hook = host[host.index('g_ardia_linux_unhandled_key = []('):host.index('g_ardia_linux_renderer_unresponsive = [](')]
        self.assertIn('.raw_key_down = event.GetType() == blink::WebInputEvent::Type::kRawKeyDown', hook)
        self.assertIn('.key_code = event.windows_key_code', hook)
        for modifier in ('kControlKey', 'kAltKey', 'kMetaKey'):
            self.assertIn(f'(modifiers & blink::WebInputEvent::{modifier}) != 0', hook)
        self.assertNotIn('kShiftKey', hook)
        self.assertIn('if (host->ReportUnhandledEscape(contents)) break;', hook)
        self.assertIn('return ardiacore::HandleLinuxAppUnhandledKey(contents, event);', hook)
        self.assertIn('    return false;\n  };', hook)
        report = host[host.index('bool ShellHostView::ReportUnhandledEscape('):host.index('std::string ShellHostView::ExtensionTabKey(')]
        self.assertLess(report.index('binding->contents() != contents'), report.index('PageTakesEscape(!!binding->page(), binding->presented, binding->pane_visible)'))
        self.assertIn('.Set("command", ardia::desktop_keys::kEscapeCommand).Set("text", "")', report)
        self.assertIn('binding->page()->EmitDocument(ardia::desktop_keys::kCommandEvent,', report)

    def test_browser_windows_advertise_it(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('  if (!is_utility()) {\n    for (const char* capability : ardia::desktop_keys::kPageKeyCapabilities) capabilities.Append(capability);\n  }', host)
        self.assertIn('kPageKeyCapabilities[] = {"tab.unhandledEscape"}', (DESKTOP / 'ac_desktop_page_keys.h').read_text())
        self.assertIn('"ac_desktop_page_keys.h"', (DESKTOP / 'BUILD.gn').read_text())

    def test_the_hook_patch_is_for_linux_and_windows_and_after_the_scroll_bar_patch(self):
        steps = [line.split() for line in (PATCHES / 'series').read_text().splitlines() if line.startswith('chromium ')]
        names = [step[1] for step in steps]
        at = names.index('chromium-linux-unhandled-key.patch')
        self.assertEqual(steps[at], ['chromium', 'chromium-linux-unhandled-key.patch', 'linux,win'])
        self.assertGreater(at, names.index('chromium-linux-thin-scroll-bars.patch'))
        self.assertEqual(names.count('chromium-linux-unhandled-key.patch'), 1)

    def test_the_hook_patch_applies_to_the_chromium_delegate_and_runs_before_the_window(self):
        if shutil.which('git') is None:
            self.skipTest('git is unavailable')
        with tempfile.TemporaryDirectory(prefix='ardia-unhandled-key-') as directory:
            target = Path(directory) / DELEGATE
            target.parent.mkdir(parents=True)
            target.write_text('\n' * 369 + CHROMIUM_DELEGATE)
            result = subprocess.run(['git', 'apply', '--whitespace=nowarn', str(PATCH)], cwd=directory,
                                    capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr)
            patched = target.read_text()
        self.assertIn('bool (*g_ardia_linux_unhandled_key)(\n    content::WebContents*,\n'
                      '    const input::NativeWebKeyboardEvent&) = nullptr;\n', patched)
        body = patched[patched.index('bool BrowserWebContentsDelegate::HandleKeyboardEvent('):]
        consume = 'if (g_ardia_linux_unhandled_key && g_ardia_linux_unhandled_key(source, event)) {\n    return true;'
        self.assertLess(body.index(consume), body.index('DevToolsWindow* devtools_window'))


if __name__ == '__main__':
    unittest.main()
