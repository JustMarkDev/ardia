import unittest
from support import REPO, LINUX, DESKTOP, run_ok_program


class SwitcherKeysTests(unittest.TestCase):
    def test_keys_map_like_the_mac_and_windows_switchers(self):
        run_ok_program(self, 'switcher_keys_test.cc')

    def test_a_bound_shortcut_pressed_in_the_switcher_reaches_it_before_being_held_back(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        pressed = host[host.index('bool ShellHostView::AcceleratorPressed('):host.index('TabBinding* ShellHostView::Binding(int id)')]
        capture = pressed[pressed.index('if (switcher_capture_) {'):pressed.index('if (command != "tabSwitcher") return true;')]
        self.assertIn('ardia::desktop_switcher::SwitcherKey(', capture)
        self.assertIn('accelerator.IsRepeat()', capture)
        self.assertIn('.Set("type", "switcherKey").Set("key", key)', capture)

    def test_the_close_key_is_the_one_the_shared_switcher_handles(self):
        self.assertIn('"close"', (DESKTOP / 'ac_desktop_switcher_keys.h').read_text())
        switcher = (REPO / 'crates/ardia-ui/src/sidebar/tab_switcher.rs').read_text()
        self.assertIn('"escape" => {', switcher)
        self.assertIn('emit.send(Msg::command(CLOSE_ROW_ID), window, cx);', switcher)
        commands = (REPO / 'crates/ardia-ui/src/window/commands.rs').read_text()
        self.assertIn('if id == crate::sidebar::tab_switcher::CLOSE_ROW_ID {', commands)
        self.assertIn('self.close_switcher_row(window, cx);', commands)
        self.assertIn('"ac_desktop_switcher_keys.h",', (DESKTOP / 'BUILD.gn').read_text())


if __name__ == '__main__':
    unittest.main()
