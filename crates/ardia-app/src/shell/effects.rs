use ardia_ui::UiHost as _;
use futures::future::{Either, select};
use gpui::ClipboardItem;

use super::{
    App, DownloadsChoice, DownloadsQuestion, Shell, ShellBackend, ShellEffect, ShellMode,
    UtilityWindowKind,
};

impl Shell {
    fn request_focus(
        &mut self,
        window: ardia_state::WindowId,
        token: Option<String>,
        cx: &mut App,
    ) {
        let pending = self.pending_focus.take().filter(|(id, _)| id == &window);
        let token = token.or_else(|| pending.and_then(|(_, token)| token));
        let background = self.coordinator.config().background;
        if let Some(handle) = self.coordinator.gpui_window(&window) {
            if background {
                let _ = handle.update(cx, |_, window, _| Self::restore_minimized(window));
            } else {
                Self::focus_window(handle, token.as_deref(), cx);
            }
        } else if !background
            && self
                .coordinator
                .store()
                .read(|state| state.windows.contains_key(&window))
        {
            self.pending_focus = Some((window, token));
        }
    }

    pub(super) fn apply(&mut self, effect: ShellEffect, cx: &mut App) {
        match effect {
            ShellEffect::OpenBrowserWindow { window, kind, host } => {
                self.open_browser_window(window, kind, host, cx)
            }
            ShellEffect::CloseWindow { window } => {
                if self
                    .pending_focus
                    .as_ref()
                    .is_some_and(|(id, _)| id == &window)
                {
                    self.pending_focus = None;
                }
                if let Some(handle) = self.coordinator.gpui_window(&window) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                self.coordinator.unregister_gpui_window(window);
                crate::window_roles::restack_utilities(&self.coordinator, cx);
            }
            ShellEffect::FocusWindow { window } => self.request_focus(window, None, cx),
            ShellEffect::FocusWindowWithToken { window, token } => {
                self.request_focus(window, Some(token), cx)
            }
            ShellEffect::DockReopened => self.coordinator.reopen(cx),
            ShellEffect::ActivateNotification { window, token } => {
                if !self.coordinator.config().background
                    && let Some(handle) = self.coordinator.gpui_window(&window)
                {
                    let _ = handle.update(cx, |_, window, _| {
                        window.activate_window_with_token(token.as_deref());
                    });
                }
            }
            ShellEffect::OpenUtility(
                kind @ (UtilityWindowKind::Onboarding | UtilityWindowKind::Intro),
            ) if !self.presented_browser => {
                self.onboarding_waits = Some(kind);
            }
            ShellEffect::OpenUtility(kind) => self.open_utility(kind, cx),
            ShellEffect::OpenOnboardingPicker => {
                self.show_utility(UtilityWindowKind::Onboarding, false, cx)
            }
            ShellEffect::IntroClosed { was_active } => self.intro_closed(was_active, cx),
            ShellEffect::UtilityCommand { kind, command } => {
                if let Some(handle) = self.utility.get(&kind).copied() {
                    let ran = handle.update(cx, |_, window, cx| {
                        window.dispatch_action(ardia_ui::keybindings::action_for(&command), cx);
                    });
                    if ran.is_err() {
                        log::debug!("{command} found the {kind:?} window closed");
                    }
                }
            }
            ShellEffect::OpenSettings {
                destination,
                activate,
            } => {
                if let Some(destination) = destination {
                    ardia_ui::settings::request(destination, cx);
                }
                self.show_utility(UtilityWindowKind::Settings, activate, cx);
            }
            ShellEffect::Platform(effect) => effect.apply(self, cx),
            ShellEffect::ChoosePath { id, request } => {
                if self.coordinator.pending_path_picker(id) {
                    let picker = request.picker();
                    let picked: futures::future::LocalBoxFuture<
                        'static,
                        crate::path_picker::Picked,
                    > = match request.open_options() {
                        Some(options) => Box::pin(ardia_ui::file_prompt::picked_path(
                            cx.prompt_for_paths(options),
                        )),
                        None => Box::pin(ardia_ui::file_prompt::picked_new_path(
                            cx.prompt_for_new_path(
                                &crate::path_picker::save_folder(),
                                request.suggested_name(),
                            ),
                        )),
                    };
                    let coordinator = self.coordinator.clone();
                    self.coordinator
                        .spawn_under(crate::counted::token(), async move {
                            let picked = picked.await;
                            if let Err(problem) = &picked {
                                log::error!("the {picker} picker {problem}");
                            }
                            coordinator.answer_path_picker(id, picked);
                        });
                }
            }
            ShellEffect::OpenPluginSettings(name) => {
                ardia_ui::settings::request_plugin_page(&name, cx);
                self.open_utility(UtilityWindowKind::Settings, cx);
            }
            ShellEffect::Confirm(request) => self.ask_confirm(request, cx),
            ShellEffect::ConfirmCloseWithDownloads {
                window,
                request,
                count,
                quitting,
            } => {
                let coordinator = self.coordinator.clone();
                self.ask_about_downloads(
                    window,
                    DownloadsQuestion::new(count, quitting),
                    false,
                    cx,
                    move |choice: DownloadsChoice| {
                        coordinator.answer_downloads_question(request, choice.leave, choice.chosen);
                    },
                );
            }
            ShellEffect::ConfirmQuitWithDownloads { count, attempt } => {
                self.ask_about_quitting_with_downloads(count, attempt, cx);
            }
            ShellEffect::DismissQuitQuestion { attempt } => Self::dismiss_quit_question(attempt),
            ShellEffect::WindowsRanOut => {
                if self.quits_with_last_window && cx.windows().is_empty() {
                    self.coordinator.quit_if_no_window_is_left();
                }
            }
            ShellEffect::PluginPageMenu(tab) => {
                if let Some(id) = self.coordinator.window_of(&tab)
                    && let Some(handle) = self.coordinator.gpui_window(&id)
                    && let Some(browser) = handle.downcast::<ardia_ui::BrowserWindowView>()
                {
                    let _ = browser.update(cx, |view, window, cx| {
                        view.show_plugin_page_menu(tab, window, cx)
                    });
                }
            }
            ShellEffect::InstallMenu => self.menus.invalidate(),
            ShellEffect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            ShellEffect::CopyImage(png) => cx.write_to_clipboard(ClipboardItem::new_image(
                &gpui::Image::from_bytes(gpui::ImageFormat::Png, png),
            )),
            ShellEffect::SyntheticInput { window, steps } => {
                let found = if window.as_str() == crate::synthetic_input::IMPORT_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::import::ImportWindowView>()
                            .is_some()
                    })
                } else if window.as_str() == crate::synthetic_input::SETTINGS_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::settings::SettingsWindowView>()
                            .is_some()
                    })
                } else if window.as_str() == crate::synthetic_input::ONBOARDING_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::onboarding::OnboardingWindowView>()
                            .is_some()
                    })
                } else if window.as_str() == crate::synthetic_input::RECORDING_PILL_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::report::pill::RecordingPillView>()
                            .is_some()
                    })
                } else {
                    self.browser_or_little_search(&window)
                };
                let Some(handle) = found else {
                    log::debug!("synthetic input for {window} has no GPUI window");
                    return;
                };
                if crate::synthetic_input::needs_appkit_sequence(&steps) {
                    let number = handle
                        .update(cx, |_, window, _| {
                            crate::mouse_shortcuts::window_number_of(window)
                        })
                        .ok()
                        .flatten();
                    let Some(number) = number else {
                        log::debug!("synthetic input for {window} has no native window");
                        return;
                    };
                    let carried = crate::counted::carried();
                    cx.spawn(async move |cx| {
                        let _counting = carried.enter();
                        let mut focus_may_have_moved = false;
                        let mut scrolled = false;
                        for step in steps {
                            let is_scroll = step.native().is_some();
                            let is_text =
                                matches!(step, crate::synthetic_input::Step::NativeText(_));
                            if scrolled && !is_scroll {
                                let drawn = handle.update(cx, |_, window, cx| {
                                    window.refresh();
                                    window.draw(cx).clear(cx);
                                });
                                if drawn.is_err() {
                                    return;
                                }
                            } else if is_text && focus_may_have_moved {
                                let (drawn, frame) = futures::channel::oneshot::channel();
                                let asked = handle.update(cx, |_, window, _| {
                                    window.on_next_frame(move |_, _| {
                                        let _ = drawn.send(());
                                    });
                                    window.refresh();
                                });
                                if asked.is_ok() {
                                    let give_up = cx
                                        .background_executor()
                                        .timer(std::time::Duration::from_millis(250));
                                    let _ = futures::future::select(frame, Box::pin(give_up)).await;
                                }
                            }
                            focus_may_have_moved = !is_text;
                            scrolled = is_scroll;
                            if step.goes_through_appkit_text_input() || is_scroll {
                                crate::synthetic_input::deliver_through_appkit(number, &step);
                                continue;
                            }
                            let delivered = handle.update(cx, |_, window, cx| match step {
                                crate::synthetic_input::Step::KeyDown(keystroke) => {
                                    window.dispatch_keystroke(keystroke, cx);
                                }
                                other => {
                                    window.dispatch_event(other.into_platform_input(), cx);
                                }
                            });
                            if delivered.is_err() {
                                return;
                            }
                        }
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                    })
                    .detach();
                    return;
                }
                let (native, steps): (Vec<_>, Vec<_>) =
                    steps.into_iter().partition(|step| step.native().is_some());
                let delivered = handle.update(cx, |_, window, cx| {
                    if !native.is_empty()
                        && let Some(number) = crate::mouse_shortcuts::window_number_of(window)
                    {
                        let scrolls: Vec<_> = native.iter().filter_map(|s| s.native()).collect();
                        crate::synthetic_input::post_native_scrolls(number, &scrolls);
                    }
                    for step in steps {
                        match step {
                            crate::synthetic_input::Step::KeyDown(keystroke) => {
                                window.dispatch_keystroke(keystroke, cx);
                            }
                            other => {
                                window.dispatch_event(other.into_platform_input(), cx);
                            }
                        }
                    }
                    window.refresh();
                });
                if delivered.is_err() {
                    log::debug!("synthetic input for {window} found the window closed");
                }
            }
            ShellEffect::RunCommand {
                window,
                window_number,
                command,
                mouse_flags,
            } => {
                let under_pointer = window_number.and_then(|wanted| {
                    let windows = self.coordinator.bridge.lock().gpui.clone();
                    windows.into_iter().find_map(|(id, handle)| {
                        handle
                            .update(cx, |_, window, _| {
                                crate::mouse_shortcuts::window_number_of(window)
                            })
                            .ok()
                            .flatten()
                            .filter(|number| *number == wanted)
                            .map(|_| id)
                    })
                });
                let state = self.coordinator.store().snapshot();
                let Some(window) =
                    crate::mouse_shortcuts::pick_window(under_pointer, Some(window), |id| {
                        state.window(id.as_str()).is_some_and(|w| w.kind.has_tabs())
                    })
                else {
                    return;
                };
                let Some(handle) = self.coordinator.gpui_window(&window) else {
                    return;
                };
                let ran = handle.update(cx, |_, window, cx| {
                    let action = match mouse_flags {
                        Some(flags) => ardia_ui::keybindings::mouse_action_for(&command, flags),
                        None => ardia_ui::keybindings::action_for(&command),
                    };
                    window.dispatch_action(action, cx);
                });
                if ran.is_err() {
                    log::debug!("a mouse shortcut found {window} closed");
                }
            }
            ShellEffect::DismissOverlay { window, generation } => {
                crate::popup_host::dismiss_overlay(&self.coordinator, &window, generation, cx)
            }
            ShellEffect::RunPageShortcut {
                window,
                command,
                hold,
            } => {
                let coordinator = self.coordinator.clone();
                let step = move |step, _: &mut App| coordinator.step_linux_page_hold(hold, step);
                match self.coordinator.gpui_window(&window) {
                    Some(handle) => crate::linux_page_keys::dispatch_page_shortcut(
                        handle,
                        ardia_ui::keybindings::action_for(&command),
                        cx,
                        step,
                    ),
                    None => step(crate::linux_page_keys::HoldStep::Finish, cx),
                }
            }
            ShellEffect::AskControlPeer { question, window } => {
                crate::control_doorbell::present(&self.coordinator, question, window, cx);
            }
            ShellEffect::DismissControlPeer { ask } => crate::control_doorbell::dismiss(ask, cx),
            ShellEffect::DisplayOptions(options) => options.apply(cx),
            ShellEffect::SystemReduceMotion(on) => cx.set_reduce_motion(on),
            ShellEffect::ScreenLocked => crate::screen_lock::locked(&self.coordinator, cx),
            ShellEffect::ToggleKeepOnTop { window } => {
                let flipped = self.coordinator.gpui_window(&window).and_then(|handle| {
                    handle
                        .update(cx, |_, native_window, _| {
                            let flipped = crate::window_roles::toggle_keep_on_top(native_window);
                            native_window.refresh();
                            flipped
                        })
                        .ok()
                        .flatten()
                });
                if let Some(floating) = flipped {
                    ardia_ui::sidebar::strip_drag::note_window_floating(&window, floating);
                    crate::window_roles::restack_utilities(&self.coordinator, cx);
                } else {
                    log::debug!("{window} can't be kept on top on this desktop");
                }
                self.sync_menu(cx);
            }
            ShellEffect::MinimizeAll => crate::app_commands::minimize_all(cx),
            ShellEffect::ArrangeInFront => crate::app_commands::arrange_in_front(cx),
            ShellEffect::ToggleLittleSearch { activation } => {
                self.toggle_little_search(activation.as_deref(), cx)
            }
            ShellEffect::TrimMemory => {
                let state = self.coordinator.store().snapshot();
                let active_tabs: std::collections::HashSet<_> = state
                    .windows
                    .values()
                    .filter_map(|window| window.active_tab().cloned())
                    .collect();
                let active_profiles: std::collections::HashSet<_> = state
                    .windows
                    .values()
                    .map(|window| window.profile_id.clone())
                    .collect();
                let aggressive =
                    crate::system_state::current_for(self.coordinator.config().force_low_power)
                        .memory_pressure
                        == crate::system_state::MemoryPressure::Critical;
                cx.trim_memory();
                ardia_ui::trim_memory_caches(aggressive, &active_tabs, &active_profiles);
                self.coordinator.trim_cold_caches(aggressive);
            }
            ShellEffect::ShowAbout => {
                crate::app_commands::show_about_panel(self.coordinator.config().background)
            }
            ShellEffect::Quit => match self.mode {
                ShellMode::Hosted => match self.coordinator.engine() {
                    Some(engine) => {
                        if let Err(problem) = engine.quit() {
                            log::warn!("the engine didn't quit: {problem}");
                            cx.quit();
                        }
                    }
                    None => cx.quit(),
                },
                ShellMode::Standalone => cx.quit(),
            },
        }
    }
}

impl Shell {
    fn ask_confirm(&self, request: crate::webkit::tabs::ConfirmRequest, cx: &mut App) {
        let id = request.id;
        let coordinator = self.coordinator.clone();
        if !coordinator.confirm_wanted(id) {
            return coordinator.unanswered_confirm(id);
        }
        let shown = request
            .window
            .as_ref()
            .and_then(|window| coordinator.gpui_window(window))
            .or_else(|| cx.active_window());
        let prompt = shown.and_then(|handle| {
            handle
                .update(cx, |_, window, cx| {
                    let answer = request.prompt().show(window, cx, &request.title);
                    (handle, answer, window.active_prompt_id())
                })
                .ok()
        });
        let Some((handle, prompt, drawn)) = prompt else {
            return coordinator.unanswered_confirm(id);
        };
        let carried = crate::counted::carried();
        cx.spawn(async move |cx| {
            let unwanted = coordinator.confirm_unwanted(id);
            let answered = select(prompt, unwanted).await;
            let _counting = carried.enter();
            match answered {
                Either::Left((Ok(choice), _)) => coordinator.answer_confirm(id, choice == 0),
                Either::Left((Err(_), _)) => coordinator.unanswered_confirm(id),
                Either::Right(((), prompt)) => {
                    drop(prompt);
                    if let Some(drawn) = drawn {
                        let _ = handle.update(cx, |_, window, cx| window.dismiss_prompt(drawn, cx));
                    }
                    coordinator.unanswered_confirm(id);
                }
            }
        })
        .detach();
    }
}
