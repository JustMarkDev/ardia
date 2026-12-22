#!/usr/bin/env python3
import pathlib
import re
import unittest

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
WIN = HERE / 'src/ardia/win'
DESKTOP = REPO / 'engine/ardiacore-desktop/src/ardia/desktop'


def method_body(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}\n', start)]


class WindowsApiV2Tests(unittest.TestCase):
    def setUp(self):
        self.api_header = (HERE / 'inputs/EngineApi.h').read_bytes()
        self.canonical_header = (REPO / 'crates/ardia-engine/include/ardia_engine_api.h').read_bytes()
        self.api = (WIN / 'api.cc').read_text()
        self.main = (WIN / 'main.cc').read_text()
        self.host = (WIN / 'host.cc').read_text()
        self.host_visibility = (WIN / 'host_visibility.cc').read_text()
        self.profiles = (WIN / 'profiles.cc').read_text()
        self.profile_ops = (WIN / 'profile_ops.cc').read_text()
        self.tab_calls = (WIN / 'tab_calls.cc').read_text()
        self.desktop_tab_calls = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()
        self.extension_view = (DESKTOP / 'ac_desktop_extension_view.cc').read_text()

    def test_every_host_entry_point_outside_the_class_is_public(self):
        header = (WIN / 'host.h').read_text()
        body = header[header.index('class Host '):]
        public = body[body.index(' public:'):body.index(' private:')]
        declared = set(re.findall(r'\b([A-Z][A-Za-z0-9]*)\(', public))
        called = set()
        for source in sorted(WIN.glob('*.cc')):
            called.update(re.findall(r'Host::Get\(\)\s*->\s*([A-Za-z0-9]+)\s*\(', source.read_text()))
        self.assertIn('ExtensionViewPlaced', called)
        self.assertEqual(called - declared, set())

    def test_devtools_uses_shared_tab_observation_and_close(self):
        state = (WIN / 'tab_state.cc').read_text()
        self.assertIn('using TabState = ardia::desktop::DesktopTabObserver;', (WIN / 'tab_state.h').read_text())
        self.assertIn('TabState::Attach(contents,', state)
        self.assertIn('delegate.send = base::BindRepeating(&Emit);', state)
        self.assertIn('ardia::desktop::DispatchDesktopTabOp(', self.tab_calls)
        self.assertNotIn('"closeDevTools"', self.tab_calls)

    def test_windows_engine_api_header_matches_canonical_v2_abi(self):
        self.assertEqual(self.api_header, self.canonical_header)
        self.assertIn('kApiV1', self.api)
        self.assertIn('kApiV2', self.api)
        for fn in ('&PostTask', '&AttachWindow', '&DetachWindow',
                   '&SetQuestionHandler', '&SetDisplayDispatch'):
            self.assertIn(fn, self.api)
        for absent in ('&WatchFd', '&UnwatchFd', '&Display'):
            self.assertNotIn(absent, self.api)
        k_api_v2 = self.api[self.api.index('const ArdiaEngineApi kApiV2 = {'):]
        k_api_v2 = k_api_v2[:k_api_v2.index('};')]
        self.assertIn('&PostTask,\n    nullptr,\n    nullptr,\n    nullptr,\n    &AttachWindow,', k_api_v2)
        start_app = method_body(self.main, 'bool StartApp(')
        self.assertIn('ARDIA_APP_ABI_VERSION_SYMBOL', start_app)
        self.assertIn('EngineApiV1()', start_app)
        self.assertIn('EngineApi()', start_app)

    def test_unhandled_page_shortcuts_ask_the_app_for_the_shown_tab(self):
        start = method_body(self.host, 'void Host::Start(')
        self.assertIn('g_ardia_linux_unhandled_key =', start)
        self.assertIn('g_ardia_linux_unhandled_key = nullptr', method_body(self.host, 'void Host::Stop('))
        self.assertIn('kRawKeyDown', start)
        self.assertIn('kAltGrKey', start)
        self.assertIn('hosted.shown != state->key()', start)
        self.assertIn('question.Set("window", base::NumberToString(ParentId(hosted.parent)))', start)
        self.assertIn('question.Set("question", "handleKey")', start)
        self.assertIn('question.Set("event", ardia::desktop::KeyEventDict(event, "down"))', start)
        self.assertIn('AskQuestion(question)', start)

    def test_windows_host_wires_v2_ops_and_extension_views(self):
        call = method_body(self.host, 'void Host::Call(')
        for verb in ('"tab.op"', '"window.op"', '"engine.op"', '"profile.op"', '"tab.call"'):
            self.assertIn(verb, call)

        tab_op = method_body(self.host, 'void Host::DispatchTabOp(')
        self.assertLess(tab_op.index('extension_views_.find(key)'), tab_op.index('Find(key)'))
        self.assertIn('CallTabOp(', tab_op)

        ext_op = method_body(self.host, 'void Host::DispatchExtensionViewOp(')
        self.assertIn('op == "nativeView"', ext_op)
        self.assertIn('WindowOfNative(hosted.view->native_window())', ext_op)
        self.assertIn('ardia::desktop::WantsDesktopPageView(args)', ext_op)
        self.assertIn('ardia::desktop::DesktopNativeViewReply(', ext_op)
        self.assertNotIn('result.Set("handle"', ext_op)
        self.assertIn('op == "hasLiveFrame"', ext_op)
        self.assertIn('ardia::desktop::HasLiveDesktopFrame(hosted.view->contents(), args)', ext_op)

        window_op = method_body(self.host, 'void Host::DispatchWindowOp(')
        for op in ('"close"', '"setInternal"', '"setAutomation"', '"openExtensionView"'):
            self.assertIn(op, window_op)
        self.assertIn('ardia::desktop::DispatchDesktopWindowOp(op, args, ParentId(window),', window_op)
        engine_op = method_body(self.host, 'void Host::DispatchEngineOp(')
        self.assertIn('ardia::desktop::DispatchDesktopEngineOp(', engine_op)
        self.assertIn('ardia::desktop::DesktopEngineOpHooks())', engine_op)

        open_ext = method_body(self.host, 'void Host::OpenExtensionView(')
        self.assertIn('FindLoadedProfile(', open_ext)
        self.assertNotIn('ResolveProfile(', open_ext)
        self.assertIn('FinishOpenExtensionView(', open_ext)

        find_loaded = method_body(self.profiles, 'Profile* FindLoadedProfile(')
        self.assertIn('ParseDesktopProfile(', find_loaded)
        self.assertIn('DesktopProfilePath(manager, *parsed)', find_loaded)
        self.assertIn('IsProfileDeletionPending(path)', find_loaded)
        self.assertNotIn('parsed.directory.empty()', find_loaded)

        self.assertIn('Host::Get()->IsAutomationBrowser(browser)', self.host_visibility)
        self.assertIn('Host::Get()->InAutomationWindow(contents)', self.host_visibility)
        self.assertIn('automation_parents_.contains(', method_body(self.host, 'bool Host::IsAutomationBrowser('))

        app_refusal = method_body(self.main, 'std::wstring AppRefusal(')
        self.assertIn('} else if (auto narrow =', app_refusal)
        self.assertIn('if (reason.empty())', app_refusal)

        create_tab = method_body(self.host, 'void Host::CreateTab(')
        self.assertIn('attach_generation_.find(parent)', create_tab)
        create_in_profile = method_body(self.host, 'void Host::CreateTabInProfile(')
        self.assertLess(create_in_profile.index('attach_generation_.find(parent)'),
                        create_in_profile.index('BrowserFor(parent, profile)'))

        finish = method_body(self.host, 'void Host::FinishOpenExtensionView(')
        self.assertIn('BrowserOf(Find(source))', finish)
        self.assertIn('kind == ardia::desktop::DesktopExtensionViewKind::kPopup', finish)
        self.assertIn('DesktopExtensionView::Open(', finish)
        self.assertLess(finish.index('MakeBareExtensionView('), finish.index('view->ShowInactive()'))

        self.assertLess(finish.index('MakeBareExtensionView('),
                        finish.index('::SetWindowSubclass(hwnd, &ExtensionViewProcedure'))
        self.assertIn('view->SetMaximumWidth(PopupMaxWidthIn(parent, *view))', finish)
        max_width = method_body(self.host, 'int PopupMaxWidthIn(')
        self.assertIn('view.ContentScale()', max_width)

        procedure = method_body(self.host, 'LRESULT CALLBACK ExtensionViewProcedure(')
        self.assertIn('HostedAsChild(window)', procedure)
        self.assertNotIn('::SetFocus(', procedure)
        self.assertIn('AddPreTargetHandler(PressFocus(),', finish)
        self.assertIn('ui::EventTarget::Priority::kSystem', finish)
        take_focus = method_body(self.host, '  static void TakeFocusFor(ui::Event* event) {')
        self.assertLess(take_focus.index('TakesFocusOnPress('), take_focus.index('::SetFocus(window)'))
        self.assertLess(procedure.rindex('::DefSubclassProc(window, message'),
                        procedure.index('ExtensionViewFocusChanged('))
        self.assertIn('::RemoveWindowSubclass(window, &ExtensionViewProcedure, id)', procedure)

        focus_changed = method_body(self.host, 'void Host::ExtensionViewFocusChanged(')
        self.assertIn('DesktopNativeWidgetAura::ForWindow(', focus_changed)
        self.assertLess(focus_changed.index('HandleActivationChanged(focused)'),
                        focus_changed.index('contents()->Focus()'))

        moved = method_body(self.host, 'void Host::ParentMoved(')
        self.assertIn('FitExtensionViewsTo(parent)', moved)
        fit = method_body(self.host, 'void Host::FitExtensionViewsTo(')
        self.assertIn('RefreshExtensionViewScales(parent);', fit)
        self.assertIn('base::BindOnce(&Host::RefreshExtensionViewScales', fit)
        refresh = method_body(self.host, 'void Host::RefreshExtensionViewScales(')
        self.assertLess(refresh.index('PopupMaxWidthIn(parent, *entry.second.view)'),
                        refresh.index('RefreshContentScale()'))
        placed = method_body(self.host, 'void Host::ExtensionViewPlaced(')
        self.assertIn('base::BindOnce(&Host::RefreshExtensionViewScales', placed)
        self.assertIn('RefreshesScaleOn(message)', procedure)
        self.assertLess(procedure.index('::DefSubclassProc(window, message'),
                        procedure.index('ExtensionViewPlaced(window)'))
        self.assertIn('static_assert(extension_view_policy::kWindowPosChanged == WM_WINDOWPOSCHANGED);',
                      self.host)
        self.assertIn('EnableAutoResize(kPopupMinimum, maximum_size_)', self.extension_view)

        detach = method_body(self.host, 'void Host::DetachWindow(')
        self.assertLess(detach.index('UnwatchParent(window)'), detach.index('CloseExtensionViewsOf(window)'))
        self.assertLess(detach.index('CloseExtensionViewsOf(window)'), detach.index('for (auto& entry : hosted_)'))
        self.assertIn('attach_generation_.erase(window)', detach)
        self.assertIn('extension_view_browsers_.erase(window)', detach)

        unwatch = method_body(self.host, 'void Host::UnwatchParent(')
        self.assertIn('parents_.erase(parent)', unwatch)
        self.assertIn('::RemoveWindowSubclass(parent, &ParentProcedure, kParentSubclass)', unwatch)

        destroying = method_body(self.host, 'void Host::ParentDestroying(')
        self.assertIn('DetachWindow(parent)', destroying)
        self.assertNotIn('parents_.erase(parent)', destroying)

        close_tab = method_body(self.host, 'base::DictValue Host::CloseTab(')
        self.assertLess(close_tab.index('extension_views_.erase(key)'), close_tab.index('core_.CloseTab('))

        closed = method_body(self.host, 'void Host::ExtensionViewClosed(')
        self.assertIn('std::unique_ptr<ardia::desktop::DesktopExtensionView> view =', closed)
        self.assertLess(closed.index('std::move(found->second.view)'), closed.index('extension_views_.erase(found)'))
        self.assertLess(closed.index('extension_views_.erase(found)'), closed.index('"windowClose"'))

        resized = method_body(self.host, 'void Host::ExtensionViewResized(')
        self.assertIn('ardia::desktop::PreferredSizeEvent(', resized)
        self.assertIn('ContentScale()', resized)
        self.assertLess(resized.index('SetMaximumWidth(PopupMaxWidthIn('),
                        resized.index('PreferredSizeEvent('))
        auto_resize = self.extension_view[self.extension_view.index('void DesktopExtensionView::ResizeDueToAutoResize('):]
        auto_resize = auto_resize[:auto_resize.index('\n}\n')]
        self.assertIn('report_.Take(new_size.width(), new_size.height(), ContentScale())', auto_resize)
        rescale = self.extension_view[self.extension_view.index('void DesktopExtensionView::RefreshContentScale('):]
        rescale = rescale[:rescale.index('\n}\n')]
        self.assertIn('report_.Rescale(ContentScale())', rescale)
        metrics = self.extension_view[self.extension_view.index('void DesktopExtensionView::OnDisplayMetricsChanged('):]
        metrics = metrics[:metrics.index('\n}\n')]
        self.assertIn('DISPLAY_METRIC_DEVICE_SCALE_FACTOR', metrics)
        self.assertIn('&DesktopExtensionView::RefreshContentScale', metrics)
        event = self.extension_view[self.extension_view.index('base::DictValue PreferredSizeEvent('):]
        event = event[:event.index('\n}\n')]
        self.assertIn('"preferredSize"', event)
        self.assertIn('event.Set("scale"', event)
        scale = self.extension_view[self.extension_view.index('float DesktopExtensionView::ContentScale('):]
        scale = scale[:scale.index('\n}\n')]
        self.assertIn('GetDeviceScaleFactor()', scale)

        info = method_body(self.host, 'base::DictValue Host::Info(')
        self.assertNotIn('"askBeforeTerminating"', info)
        self.assertNotIn('"reportsQuitCancelled"', info)

        engine_op = method_body(self.host, 'void Host::DispatchEngineOp(')
        for op in ('"chromiumVersion"', '"keepAliveState"', '"readClipboardText"',
                   '"writeClipboardText"'):
            self.assertIn(op, engine_op)
        self.assertNotIn('"askBeforeTerminating"', engine_op)
        self.assertNotIn('"answerTerminate"', engine_op)
        self.assertIn('Error("unsupported")', engine_op)

    def test_windows_api_lifecycle_guards_tasks_and_replies(self):
        admit = method_body(self.api, 'bool TryAdmitUiTask(')
        self.assertIn('\n  std::lock_guard<std::mutex> lock(state.mutex);\n', admit)
        self.assertNotIn('\n  {\n', admit)
        self.assertLess(admit.index('\n  std::lock_guard<std::mutex> lock(state.mutex);\n'),
                        admit.index('state.ui_runner->PostTask'))
        self.assertLess(admit.index('\n  std::lock_guard<std::mutex> lock(state.mutex);\n'),
                        admit.index('state.ui_runner->PostDelayedTask'))

        post_task = method_body(self.api, 'int32_t ARDIA_CALL PostTask(')
        self.assertIn('TryAdmitUiTask(delay, std::move(closure))', post_task)

        can_reply = method_body(self.api, 'bool CanDeliverReply(')
        self.assertIn('state.phase == ApiPhase::kStopping && is_inline', can_reply)
        self.assertIn('state.inline_call_depth > 0', can_reply)

        host_call = method_body(self.api, 'void ARDIA_CALL HostCall(')
        self.assertIn('DeliverWrongThread(reply, context)', host_call)
        self.assertIn('ScopedInlineCall inline_scope;', host_call)
        self.assertIn('std::make_unique<AppReply>(reply, context, inline_flag)', host_call)
        self.assertIn('*inline_flag = false;', host_call)

        engine_call = method_body(self.api, 'void ARDIA_CALL EngineCall(')
        self.assertIn('DeliverWrongThread(reply, context)', engine_call)
        self.assertIn('ScopedInlineCall inline_scope;', engine_call)
        self.assertIn('&ServiceReplyTrampoline', engine_call)
        self.assertNotIn('call(directory.c_str(), arguments.c_str(), reply,', engine_call)
        self.assertIn('*inline_flag = false;', engine_call)

        trampoline = method_body(self.api, 'void ServiceReplyTrampoline(')
        self.assertIn('reply->SendSecretJson(', trampoline)

        finish_start = method_body(self.api, 'void FinishApiStart(')
        self.assertIn('state.ui_runner.reset();', finish_start)

        deliver = method_body(self.api, 'void DeliverValue(')
        self.assertIn('reply->SendValue(result);', deliver)

        tab_op = method_body(self.desktop_tab_calls, 'bool DispatchDesktopTabOp(')
        self.assertLess(tab_op.index('args.FindDouble("factor")'), tab_op.index('args.FindDouble("zoom")'))
        self.assertIn('HasLiveDesktopFrame(contents, args)', tab_op)

    def test_windows_profile_ops_routes_all_ops_through_desktop_layer(self):
        run_profile = method_body(self.profile_ops, 'void RunProfileOp(')
        self.assertNotIn('!= "loadComponentExtension"', run_profile)
        self.assertIn('options.service_call =', run_profile)
        self.assertIn('options.release_session =', run_profile)
        self.assertIn('DispatchDesktopProfileOp(', run_profile)

    def test_windows_tab_calls_keeps_v1_compat_and_adds_v2_tab_op(self):
        self.assertIn('bool CallTabMethod(', self.tab_calls)
        tab_op = method_body(self.tab_calls, 'bool CallTabOp(')
        self.assertIn('BuildTabCallHooks(false,', tab_op)
        self.assertIn('DispatchDesktopTabOp(', tab_op)
        self.assertNotIn('hooks.native_view', self.tab_calls)
        self.assertNotIn('hooks.discard', self.tab_calls)


if __name__ == '__main__':
    unittest.main()
