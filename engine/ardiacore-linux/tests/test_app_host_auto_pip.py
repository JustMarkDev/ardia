from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
LINUX = ROOT / 'src/ardia/linux'
APP_HOST = LINUX / 'ac_linux_app_host.cc'


def body(source, start, end):
    text = source[source.index(start):]
    return text[:text.index(end)]


class AppHostAutoPictureInPictureTests(unittest.TestCase):
    def setUp(self):
        self.host = APP_HOST.read_text()

    def test_the_app_host_answers_whether_a_tab_is_shown_from_what_it_showed(self):
        shown = body(self.host, 'int AppTabShownForAutoPictureInPicture(', 'void AppTabLeftForAutoPictureInPicture(')
        self.assertIn('ShownByHost(contents)', shown)
        self.assertIn('return shown ? (*shown ? 1 : 0) : -1;', shown)
        self.assertEqual(self.host.count('g_ardia_linux_tab_shown = &AppTabShownForAutoPictureInPicture;'), 2)
        self.assertEqual(self.host.count('g_ardia_linux_tab_shown = nullptr;'), 2)

    def test_a_left_tab_tells_automatic_picture_in_picture_once_its_page_is_hidden(self):
        left = body(self.host, 'void AppTabLeftForAutoPictureInPicture(', 'void NoteAppTabLeftForAutoPictureInPicture(')
        self.assertIn('ShownByHost(contents.get()) != false', left)
        self.assertIn('helper->OnTabActivatedChanged(false);', left)
        note = body(self.host, 'void NoteAppTabLeftForAutoPictureInPicture(', 'void NoteAppTabReturnedForAutoPictureInPicture(')
        self.assertIn('DepartWhenLinuxPageHidden(', note)
        self.assertIn('&AppTabLeftForAutoPictureInPicture, contents->GetWeakPtr()', note)

    def test_returning_cancels_the_departure_and_closes_the_player_only_for_a_tab_that_was_left(self):
        returned = body(self.host, 'void NoteAppTabReturnedForAutoPictureInPicture(', 'using AppExtensionView')
        self.assertLess(returned.index('ReturnBeforeLinuxPageHidden(contents);'), returned.index('if (!was_left)'))
        self.assertLess(returned.index('if (!was_left)'), returned.index('helper->OnTabActivatedChanged(true);'))

    def test_hiding_or_replacing_the_shown_tab_leaves_it_and_showing_a_tab_returns_to_it(self):
        show = body(self.host, '  base::DictValue ShowTab(const base::DictValue& args, uint64_t parent) {', '  base::DictValue CloseTab(')
        hidden = body(show, 'if (!args.FindBool("visible").value_or(true)) {', 'return OkDict();')
        self.assertLess(hidden.index('HidePage(browser, found->second, false);'),
                        hidden.index('NoteAppTabLeftForAutoPictureInPicture(contents);'))
        self.assertLess(show.index('NoteShownTabLeft(browser, previous);'),
                        show.index('NoteAppTabLeftForAutoPictureInPicture(previous);'))
        self.assertLess(show.index('const bool was_left = ShownByHost(contents) == false;'),
                        show.index('NoteTabShownByHost(contents, true);'))
        self.assertIn('NoteAppTabReturnedForAutoPictureInPicture(contents, was_left);', show)

    def test_closing_or_detaching_a_window_never_opens_automatic_picture_in_picture(self):
        hide = body(self.host, '  void HidePage(Browser* browser, HostedBrowser& hosted, bool reparent_to_root) {', '  base::DictValue ShowTab(')
        self.assertNotIn('NoteAppTabLeftForAutoPictureInPicture', hide)
        left = body(self.host, '  void NoteShownTabLeft(Browser* browser, content::WebContents* shown) {', '  void HidePage(')
        self.assertNotIn('NoteAppTabLeftForAutoPictureInPicture', left)
        self.assertEqual(self.host.count('NoteAppTabLeftForAutoPictureInPicture('), 3)


if __name__ == '__main__':
    unittest.main()
