import unittest
from support import LINUX, run_ok_program, between as body


class CaptureTests(unittest.TestCase):
    def test_requests_parse_exactly_and_switching_needs_one_enabled_share_instead_button(self):
        run_ok_program(self, 'capture_test.cc')

    def test_switch_and_stop_use_chromiums_tab_sharing_infobar_and_capture_indicator(self):
        source = (LINUX / 'ac_linux_capture.cc').read_text()
        switch = body(source, 'bool ShareLinuxTabInstead(', 'bool StopLinuxCapture(')
        self.assertIn('infobars::InfoBarDelegate::TAB_SHARING_INFOBAR_DELEGATE', switch)
        self.assertIn('content::RenderFrameHost::FromID(sharing->capturer_id())', switch)
        self.assertLess(switch.index('linux_capture::SharesInstead('), switch.index('found->ShareThisTabInstead();'))
        stop = source[source.index('bool StopLinuxCapture('):]
        self.assertIn('StopMediaCapturing(capturer, MediaStreamCaptureIndicator::MediaType::kDisplayMedia)', stop)

    def test_the_host_routes_both_calls_only_to_tabs_of_its_own_session_and_advertises_them(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        route = body(host, 'if (name == ardiacore::linux_capture::kChangeCaptureSourceCall ||', 'if (name == ardiacore::kLinuxPeekOtherSiteTabsRoute) {')
        self.assertIn('ardiacore::linux_capture::ParseCaptureRequest(', route)
        self.assertIn('ardiacore::linux_capture::ReachesTab(', route)
        self.assertIn('host_->BindingForKey(request->target)', route)
        self.assertIn('for (const char* capability : ardiacore::linux_capture::kCaptureCapabilities) capabilities.Append(capability);', host)
        self.assertIn('"ac_linux_capture.cc"', (LINUX / 'BUILD.gn').read_text())


if __name__ == '__main__':
    unittest.main()
