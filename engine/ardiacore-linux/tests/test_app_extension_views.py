import re
import unittest
from support import LINUX, DESKTOP, inline_body as body


def top_body(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}\n', start)]


class AppExtensionViewTests(unittest.TestCase):
    def setUp(self):
        self.host = (LINUX / 'ac_linux_app_host.cc').read_text()
        self.view = (DESKTOP / 'ac_desktop_extension_view.cc').read_text()
        self.tab_calls = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()
        self.host_core = (DESKTOP / 'ac_desktop_host_core.cc').read_text()

    def test_a_toolbar_click_runs_reads_and_opens_through_the_app_host(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        self.assertRegex(tab_op, r'\bDispatchDesktopTabOp\(\s*contents,\s*StringArg\(args, "op"\),'
                                 r'\s*args,\s*done,\s*TabCallHooks\(\)\s*\)')
        shared_op = top_body(self.tab_calls, 'bool DispatchDesktopTabOp(')
        hooks = body(self.host, 'DesktopTabCallHooks TabCallHooks(')
        for op, hook_field, helper in (
            ('executeExtensionAction', 'hooks.execute_extension_action', 'ardia::LinuxExecuteExtensionAction('),
            ('actionStates', 'hooks.action_states', 'ardia::LinuxExtensionActionStates('),
            ('sidePanelUrl', 'hooks.side_panel_url', 'ardia::LinuxExtensionSidePanelUrl('),
        ):
            branch_start = shared_op.index(f'if (op == "{op}"')
            branch = shared_op[branch_start:shared_op.index('\n  }\n', branch_start)]
            self.assertIn(f'{hook_field}.Run(', branch)
            self.assertIn(hook_field, hooks)
            self.assertLess(hooks.index(hook_field), hooks.index(helper))
        window_op = body(self.host, 'void DispatchWindowOp(')
        self.assertIn('op == "openExtensionView"', window_op)
        self.assertLess(window_op.index('op == "openExtensionView"'), window_op.index('reply.SendError("unsupported")'))

    def test_the_view_belongs_to_the_page_that_asked_for_it_in_a_split_window(self):
        hooks = body(self.host, 'DesktopTabCallHooks TabCallHooks(')
        for field, helper in (('execute_extension_action', 'LinuxExecuteExtensionAction'),
                              ('side_panel_url', 'LinuxExtensionSidePanelUrl')):
            with self.subTest(field=field):
                start = hooks.index(f'hooks.{field} =')
                hook = re.split(r'\n    (?:hooks\.|return hooks;)', hooks[start:], maxsplit=1)[0]
                self.assertLess(hook.index(f'ardia::{helper}('),
                                hook.index('host->NoteExtensionViewBrowser(host->BrowserOf(contents))'))
        finish = body(self.host, 'void FinishOpenExtensionView(')
        self.assertIn('BrowserOf(FindTab(source))', finish)
        self.assertIn('kind == AppExtensionViewKind::kPopup', finish)
        closed = body(self.host, 'void OnBrowserClosed(')
        self.assertIn('extension_view_browsers_', closed)
        self.assertIn('extension_view_browsers_.erase(window_handle)', body(self.host, 'void DetachWindow('))

    def test_an_extension_view_key_answers_its_own_native_view_before_any_tab_lookup(self):
        tab_op = body(self.host, 'void DispatchTabOp(')
        self.assertLess(tab_op.index('extension_views_.find(key)'), tab_op.index('FindTab(key)'))
        view_op = body(self.host, 'void DispatchExtensionViewOp(')
        self.assertIn('op == "nativeView"', view_op)
        self.assertIn('WaylandSurfaceOfNative(native)', view_op)
        self.assertIn('X11WindowOfNative(native)', view_op)
        self.assertIn('reply.SendValue(ardia::desktop::DesktopNativeViewReply(handle));', view_op)
        self.assertNotIn('result.Set("handle"', view_op)
        self.assertIn('ardia::desktop::HasLiveDesktopFrame(hosted.view->contents(), args)', view_op)
        tab_native_view = body(self.host, 'void NativeViewOp(')
        self.assertIn('std::move(reply).Run(base::Value());', tab_native_view)
        self.assertIn('ardia::desktop::DesktopNativeViewReply(handle)', tab_native_view)
        self.assertNotIn('result.Set("handle"', tab_native_view)
        shared = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()
        reply = shared[shared.index('base::Value DesktopNativeViewReply('):]
        reply = reply[:reply.index('\n}\n')]
        self.assertLess(reply.index('if (handle == 0) {\n    return base::Value();'), reply.index('result.Set("handle"'))

    def test_the_view_is_a_normal_window_wayland_hosts_like_a_page(self):
        self.assertIn('views::Widget::InitParams::TYPE_WINDOW)', self.view)
        self.assertNotIn('TYPE_WINDOW_FRAMELESS', self.view)
        self.assertIn('views::NativeFrameView', self.view)
        build = self.view[self.view.index('void DesktopExtensionView::BuildWidget('):]
        build = build[:build.index('\n}\n')]
        self.assertNotIn('widget_->SetContentsView(', build)
        self.assertLess(build.index('delegate_->SetContentsView('), build.index('widget_->Init('))
        self.assertIn('configure_params', build)
        finish = body(self.host, 'void FinishOpenExtensionView(')
        self.assertIn('params->wayland_app_id = kHostedPageWindowClass', finish)
        self.assertIn('DetachWaylandNative(window)', finish)
        self.assertLess(finish.index('ParkX11PageWindow('), finish.index('view->ShowInactive()'))
        place = body(self.host, 'base::DictValue PlaceNativePage(')
        self.assertLess(place.index('ExtensionViewWithSurface('), place.index('HostedBrowserWithSurface('))
        placed = body(self.host, 'base::DictValue PlaceExtensionView(')
        self.assertLess(placed.index('PlaceWaylandNative('), placed.index('hosted.view->ShowInactive()'))

    def test_a_view_closes_with_its_window_and_tells_the_app_when_chrome_closes_it(self):
        detach = body(self.host, 'void DetachWindow(')
        self.assertLess(detach.index('CloseExtensionViewsOf(window_handle)'), detach.index('for (auto& [browser, hosted] : hosted_)'))
        close = body(self.host, 'base::DictValue CloseTab(')
        self.assertLess(close.index('extension_views_.erase(key)'), close.index('core_.CloseTab('))
        shared_close = top_body(self.host_core, 'base::DictValue DesktopHostCore::CloseTab(')
        self.assertIn('FindTab(key)', shared_close)
        closed = body(self.host, 'void ExtensionViewClosed(')
        self.assertLess(closed.index('"windowClose"'), closed.index('extension_views_.erase(found)'))
        resized = body(self.host, 'void ExtensionViewResized(')
        self.assertIn('ardia::desktop::PreferredSizeEvent(', resized)
        self.assertIn('ContentScale()', resized)
        for teardown in ('OnBrowserClosed', 'OnExtensionUnloaded', 'OnProfileWillBeDestroyed', 'OnShutdown',
                         'OnExtensionHostRegistryShutdown'):
            method = self.view[self.view.index(f'void DesktopExtensionView::{teardown}('):]
            method = method[:method.index('\n}\n')]
            self.assertIn('CloseNow();', method, teardown)
        self.assertRegex(self.view, re.compile(r'ClosedByChrome\([^)]*\) \{\n  CloseSoon\(\);'))
        destructor = self.view[self.view.index('DesktopExtensionView::~DesktopExtensionView('):]
        destructor = destructor[:destructor.index('\n}\n')]
        self.assertLess(destructor.index('before_widget_close_'), destructor.index('widget_->CloseNow()'))


if __name__ == '__main__':
    unittest.main()
