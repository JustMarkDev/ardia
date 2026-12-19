use super::*;

define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArdiaGpuiWebKitPage"]
        #[ivars = Ivars]
        pub struct PageDelegate;

        unsafe impl NSObjectProtocol for PageDelegate {}

        unsafe impl WKNavigationDelegate for PageDelegate {
            #[unsafe(method(webView:decidePolicyForNavigationAction:preferences:decisionHandler:))]
            unsafe fn decide(
                &self,
                web: &WKWebView,
                action: &WKNavigationAction,
                preferences: &WKWebpagePreferences,
                handler: &block2::DynBlock<
                    dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>),
                >,
            ) {
                decide_navigation(self, web, action, preferences, handler);
            }

            #[unsafe(method(webView:didStartProvisionalNavigation:))]
            unsafe fn started(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                self.ivars().site_data_navigation.replace(navigation.map(|navigation| navigation.retain()));
                drop_waiting_for_page_navigation(self, navigation);
                provisional_started(self, web);
                self.queue_navigation();
            }

            #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
            unsafe fn redirected(&self, _web: &WKWebView, navigation: Option<&WKNavigation>) {
                self.ivars()
                    .site_data_navigation
                    .replace(navigation.map(|navigation| navigation.retain()));
            }

            #[unsafe(method(webView:didCommitNavigation:))]
            unsafe fn committed(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                self.on_commit(web, self.finish_site_data_navigation(navigation));
            }

            #[unsafe(method(webView:didFinishNavigation:))]
            unsafe fn finished(&self, web: &WKWebView, navigation: Option<&WKNavigation>) {
                if self.finish_site_data_navigation(navigation) {
                    self.emit(WebKitEvent::PendingLoadEnded);
                }
                if self.ivars().muted.get() {
                    apply_mute(web, true);
                }
                self.queue_navigation();
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            unsafe fn failed_early(
                &self,
                web: &WKWebView,
                navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                if self.finish_site_data_navigation(navigation) {
                    self.emit(WebKitEvent::PendingLoadEnded);
                }
                load_failed(self, web, error, false);
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            unsafe fn failed(
                &self,
                web: &WKWebView,
                _navigation: Option<&WKNavigation>,
                error: &NSError,
            ) {
                load_failed(self, web, error, true);
            }

            #[unsafe(method(webViewWebContentProcessDidTerminate:))]
            unsafe fn terminated(&self, web: &WKWebView) {
                reveal_initial_page(web);
                if let Some(tab) = self.ivars().tab.borrow().as_ref()
                    && let Some(host) = crate::host::current()
                {
                    host.page_gone(tab);
                }
                cancel_dialogs(self);
                self.emit(WebKitEvent::Crashed);
                self.queue_navigation();
            }
        }

        unsafe impl WKUIDelegate for PageDelegate {
            #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
            unsafe fn create_window(
                &self,
                web: &WKWebView,
                configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                features: &WKWindowFeatures,
            ) -> Option<Retained<WKWebView>> {
                self.open_window(web, configuration, action, features)
            }

            #[unsafe(method(webViewDidClose:))]
            unsafe fn did_close(&self, web: &WKWebView) {
                if self.ivars().tab.borrow().is_none() {
                    close_held_view(web);
                    return;
                }
                self.emit(WebKitEvent::WindowClose);
            }

            #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
            unsafe fn alert(
                &self,
                _web: &WKWebView,
                message: &NSString,
                frame: &WKFrameInfo,
                handler: &block2::DynBlock<dyn Fn()>,
            ) {
                script_alert(self, &message.to_string(), frame, handler.copy());
            }

            #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
            unsafe fn confirm(
                &self,
                _web: &WKWebView,
                message: &NSString,
                frame: &WKFrameInfo,
                handler: &block2::DynBlock<dyn Fn(Bool)>,
            ) {
                script_confirm(self, &message.to_string(), frame, handler.copy());
            }

            #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
            unsafe fn prompt(
                &self,
                _web: &WKWebView,
                prompt: &NSString,
                default: Option<&NSString>,
                frame: &WKFrameInfo,
                handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
            ) {
                script_prompt(self, &prompt.to_string(), default, frame, handler.copy());
            }
        }

        impl PageDelegate {
            #[unsafe(method(_webView:getContextMenuFromProposedMenu:forElement:userInfo:completionHandler:))]
            fn context_menu(
                &self,
                web: &WKWebView,
                menu: &objc2_app_kit::NSMenu,
                element: &AnyObject,
                _info: *mut AnyObject,
                handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
            ) {
                let page = Weak::new(self);
                let emit: crate::context_menu::mac::Emit =
                    std::rc::Rc::new(move |command| {
                        if let Some(page) = page.load() {
                            page.emit(WebKitEvent::Menu(command));
                        }
                    });
                let tab = self.ivars().tab.borrow().clone();
                let tab_can_go_back = tab
                    .zip(crate::host::coordinator())
                    .is_some_and(|(tab,c)|c.can_go_back(&tab));
crate::context_menu::mac::present(
                    web,
                    menu,
                    element,
                    handler,
                    emit,
                    tab_can_go_back,
                );
            }

            #[unsafe(method(_webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:completionHandler:))]
            unsafe fn create_window_later(
                &self,
                web: &WKWebView,
                configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                features: &WKWindowFeatures,
                handler: &block2::DynBlock<dyn Fn(*mut WKWebView)>,
            ) {
                self.open_window_later(web, configuration, action, features, handler.copy());
            }

            #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
            fn media_capture(
                &self,
                _web: &WKWebView,
                origin: &AnyObject,
                _frame: &AnyObject,
                kind: isize,
                handler: &block2::DynBlock<dyn Fn(isize)>,
            ) {
                ask_capture(
                    self,
                    origin,
                    crate::permissions::capture_kinds(kind),
                    handler.copy(),
                );
            }

            #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
            fn open_panel(
                &self,
                _web: &WKWebView,
                parameters: &AnyObject,
                frame: &AnyObject,
                handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
            ) {
                run_open_panel(self, parameters, frame, handler.copy());
            }

            #[unsafe(method(_webView:requestGeolocationPermissionForOrigin:initiatedByFrame:decisionHandler:))]
            fn location(
                &self,
                _web: &WKWebView,
                origin: &AnyObject,
                _frame: &AnyObject,
                handler: &block2::DynBlock<dyn Fn(isize)>,
            ) {
                if background() {
                    log::info!("[webkit] location request (background mode, denied so macOS never asks)");
                    handler.call((PERMISSION_DENY,));
                    return;
                }
                ask_capture(self, origin, vec!["location".into()], handler.copy());
            }

            #[unsafe(method(_webView:requestDisplayCapturePermissionForOrigin:initiatedByFrame:withSystemAudio:decisionHandler:))]
            fn display_capture(
                &self,
                web: &WKWebView,
                origin: &AnyObject,
                _frame: &AnyObject,
                _system_audio: Bool,
                handler: &block2::DynBlock<dyn Fn(isize)>,
            ) {
                ask_display(self, web, origin, handler.copy());
            }

            #[unsafe(method(_webViewFullscreenMayReturnToInline:))]
            fn fullscreen_may_return_to_inline(&self, web: &WKWebView) {
                let Some(ours) = self.web() else {
                    return;
                };
                if !std::ptr::eq(Retained::as_ptr(&ours), web) {
                    return;
                }
                if self.ivars().tab.borrow().is_none() || self.ivars().sink.borrow().is_none() {
                    return;
                }
                let from_other_app = unsafe {
                    let app: *mut AnyObject =
                        msg_send![objc2::class!(NSApplication), sharedApplication];
                    if app.is_null() {
                        false
                    } else {
                        let active: bool = msg_send![app, isActive];
                        if !background() && let Some(host) = crate::host::current() {
                            host.pip_return(!active);
                        }
                        if !active && !background() {
                            let current: *mut AnyObject =
                                msg_send![objc2::class!(NSRunningApplication), currentApplication];
                            if !current.is_null() {
                                let _: bool = msg_send![current, activateWithOptions: 3usize];
                            }
                            let _: () = msg_send![app, activateIgnoringOtherApps: true];
                        }
                        !active
                    }
                };
                unsafe {
                    let superview: Option<Retained<AnyObject>> = msg_send![web, superview];
                    let mut target_window: Option<Retained<AnyObject>> = msg_send![web, window];
                    if let Some(container) = superview.as_ref()
                        && container.class().name().to_string_lossy() == "GPUINativeViewContainer"
                    {
                        let hidden: bool = msg_send![&**container, isHidden];
                        if hidden {
                            let _: () = msg_send![&**container, setHidden: false];
                        }
                        if target_window.is_none() {
                            target_window = msg_send![&**container, window];
                        }
                    }
                    let web_hidden: bool = msg_send![web, isHidden];
                    if web_hidden {
                        let _: () = msg_send![web, setHidden: false];
                    }
                    if !background()
                        && let Some(window) = target_window.as_ref()
                    {
                        let mini: bool = msg_send![&**window, isMiniaturized];
                        if mini {
                            let _: () =
                                msg_send![&**window, deminiaturize: std::ptr::null::<AnyObject>()];
                        }
                        let _: () = msg_send![
                            &**window,
                            makeKeyAndOrderFront: std::ptr::null::<AnyObject>()
                        ];
                    }
                }
                self.emit(WebKitEvent::ActivateForPictureInPicture { from_other_app });
            }

            #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
            fn observe(
                &self,
                key: Option<&NSString>,
                _object: Option<&AnyObject>,
                _change: Option<&AnyObject>,
                _context: *mut c_void,
            ) {
                let Some(key) = key.map(|k| k.to_string()) else {
                    return;
                };
                self.key_changed(&key);
            }

            #[unsafe(method(ardiaFlushNavigation))]
            fn flush(&self) {
                self.ivars().queued.set(false);
                if let Some(web) = self.web() {
                    let mut nav = snapshot(&web);
                    if let Some(color) = self.ivars().reported_theme.borrow().clone() {
                        nav.theme_color = Some(color);
                    }
                    adjust_snapshot(self, &mut nav);
                    self.emit(WebKitEvent::Navigation(nav));
                }
            }

            #[unsafe(method(ardiaShowNextDialog))]
            fn show_next_dialog_now(&self) {
                show_next_dialog_later(self);
            }

            #[unsafe(method(ardiaAnswerDialog:))]
            fn answer_dialog_button(&self, sender: &AnyObject) {
                let response: isize = unsafe { msg_send![sender, tag] };
                answer_dialog_from(self, sender, response);
            }

            #[unsafe(method(control:textView:doCommandBySelector:))]
            fn dialog_field_command_now(
                &self,
                control: &AnyObject,
                _view: &AnyObject,
                command: Sel,
            ) -> Bool {
                Bool::new(dialog_field_command(self, control, command))
            }

            #[unsafe(method(ardiaSaveHistory))]
            fn save_history(&self) {
                run_scheduled_history_save(self);
            }

            #[unsafe(method(ardiaLoadUrl:))]
            fn load_url_later(&self, url: &NSString) {
                queue_delegate_load(self, url.to_string());
            }

            #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
            fn decide_response(
                &self,
                _web: &WKWebView,
                response: &AnyObject,
                handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
            ) {
                let policy = response_policy(response, |hsts| {
                    with_safety(self, |s| s.pending_hsts = hsts);
                });
                handler.call((policy,));
            }

            #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
            fn action_download(&self, web: &WKWebView, _action: &AnyObject, download: &AnyObject) {
                adopt_download(self, web, download);
            }

            #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
            fn response_download(&self, web: &WKWebView, _response: &AnyObject, download: &AnyObject) {
                adopt_download(self, web, download);
            }

            #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
            fn challenge(
                &self,
                _web: &WKWebView,
                challenge: &AnyObject,
                handler: &block2::DynBlock<dyn Fn(isize, *mut AnyObject)>,
            ) {
                answer_challenge(self, challenge, handler.copy());
            }

            #[unsafe(method(_webView:didFindMatches:forString:withMatchIndex:))]
            fn did_find(&self, web: &AnyObject, matches: usize, string: &NSString, index: isize) {
                if !self.same_find(web, string) {
                    return;
                }
                let found = matches.min(FIND_MAX_COUNT);
                let ordinal = usize::try_from(index)
                    .ok()
                    .filter(|i| *i < found)
                    .map(|i| i + 1);
                let count = found.max(1);
                let active = {
                    let mut find = self.ivars().find.borrow_mut();
                    find.active = ordinal.unwrap_or(find.active).clamp(1, count);
                    find.active
                };
                self.emit(WebKitEvent::FindMatches(Some(count as u32), active as u32));
            }

            #[unsafe(method(_webView:didCountMatches:forString:))]
            fn did_count(&self, web: &AnyObject, matches: usize, string: &NSString) {
                if matches == 0 || !self.same_find(web, string) {
                    return;
                }
                let active = self.ivars().find.borrow().active as u32;
                self.emit(WebKitEvent::FindMatches(
                    Some(matches.min(FIND_MAX_COUNT) as u32),
                    active,
                ));
            }

            #[unsafe(method(_webView:didFailToFindString:))]
            fn did_fail_find(&self, web: &AnyObject, string: &NSString) {
                if !self.same_find(web, string) {
                    return;
                }
                self.ivars().find.borrow_mut().active = 0;
                self.emit(WebKitEvent::FindMatches(Some(0), 0));
            }
        }
    );
