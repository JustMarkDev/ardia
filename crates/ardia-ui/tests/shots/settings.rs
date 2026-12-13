use super::*;

pub(super) fn shoot_the_on_launch_choices_in_settings() {
    for appearance in ["light", "dark"] {
        let mut shot = Shot::settings(
            Pane::General,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("restoreSession", true)
                .set("restoreTabsUnloaded", true),
            |_| {},
        );
        let (top, height) = reveal(&mut shot, "popup:general.windowsAndTabs");
        shot.save(&format!("on-launch-row-{appearance}"), top, height);
        let at = bounds_of(&mut shot, "popup:general.windowsAndTabs").center();
        click(&mut shot, at, 1);
        shot.save(&format!("on-launch-menu-{appearance}"), top, height + 80);
    }
}

pub(super) fn shoot_a_launch_with_tabs_kept_unloaded() {
    for appearance in ["light", "dark"] {
        for (unloaded, mode) in [
            (false, "keep-windows-and-tabs"),
            (true, "keep-tabs-unloaded"),
        ] {
            let shot = Shot::open(|host, window| {
                let tabs = tabs_awake_in_chromium(host, window, appearance, TabLayout::Sidebar);
                host.dispatch(Action::ActivateTab {
                    tab: tabs[2].clone(),
                });
                host.dispatch(Action::UpdateSettings {
                    patch: SettingsPatch::new()
                        .set("restoreSession", true)
                        .set("restoreTabsUnloaded", unloaded),
                    from_sync: false,
                });
            });
            let mut shot = shot.relaunched();
            shot.film_frame(&format!("launch-{mode}-{appearance}"), 0, 900, 520);
        }
    }
}

pub(super) fn shoot_settings_sync_location() {
    for dark in [false, true] {
        let platform = gpui_platform::current_platform(true);
        let mut cx = HeadlessAppContext::with_platform(
            platform.text_system(),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        host.queue_sync_answer(ardia_ui::sync_api::SyncAnswer::Folder(Some(
            ardia_ui::sync_api::FolderInfo {
                path: ardia_ui::sync_api::relay_location(ardia_ui::sync_api::DEFAULT_RELAY_URL),
                exists: true,
                writable: true,
                ..ardia_ui::sync_api::FolderInfo::default()
            },
        )));
        host.open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            from_sync: false,
        });
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                ardia_ui::settings::request_pane(ardia_ui::settings::rows::Pane::General, cx);
                ardia_ui::open_settings_window(shared, cx)
            })
            .expect("settings open");
        let mut shot = Shot {
            cx,
            host,
            window: WindowId::new("settings"),
            handle,
        };
        shot.settle();
        let (top, height) = reveal(&mut shot, "sync-more");
        shot.save(
            if dark {
                "settings-sync-dark"
            } else {
                "settings-sync-light"
            },
            top,
            height,
        );
    }
}

pub(super) fn shoot_settings_sync_pairing() {
    for dark in [false, true] {
        let platform = gpui_platform::current_platform(true);
        let mut cx = HeadlessAppContext::with_platform(
            platform.text_system(),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        let relay_path = ardia_ui::sync_api::relay_location(ardia_ui::sync_api::DEFAULT_RELAY_URL);
        let info = ardia_ui::sync_api::FolderInfo {
            path: relay_path.clone(),
            exists: true,
            writable: true,
            ..ardia_ui::sync_api::FolderInfo::default()
        };
        let mut status = ardia_ui::host_data::SyncStatus {
            enabled: true,
            folder: Some(relay_path),
            ..Default::default()
        };
        status.engine.state = ardia_ui::sync_api::SyncState::Updated;
        status.engine.folder_info = Some(info.clone());
        host.set_sync_status(status);
        host.queue_sync_answer(ardia_ui::sync_api::SyncAnswer::Folder(Some(info)));
        host.queue_sync_answer(ardia_ui::sync_api::SyncAnswer::PairingOpened(
            ardia_ui::sync_api::PairingSlotView {
                slot_id: "slot-demo".to_owned(),
                code: "K7M3XP".to_owned(),
                expires_at_ms: 9_999_999_999_999,
            },
        ));
        host.open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            from_sync: false,
        });
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                ardia_ui::settings::request_pane(ardia_ui::settings::rows::Pane::General, cx);
                ardia_ui::open_settings_window(shared, cx)
            })
            .expect("settings open");
        let mut shot = Shot {
            cx,
            host,
            window: WindowId::new("settings"),
            handle,
        };
        shot.settle();
        let _ = reveal(&mut shot, "sync-connect");
        let connect_bounds = shot
            .cx
            .update_window(shot.handle, |_, window, _| {
                window.debug_bounds("sync-connect")
            })
            .expect("window open")
            .expect("sync-connect");
        click(&mut shot, connect_bounds.center(), 1);
        shot.settle();
        let open_bounds = shot
            .cx
            .update_window(shot.handle, |_, window, _| {
                window.debug_bounds("sync-pairing-open")
            })
            .expect("window open")
            .expect("sync-pairing-open");
        click(&mut shot, open_bounds.center(), 1);
        shot.settle();
        shot.save(
            if dark {
                "settings-sync-pairing-dark"
            } else {
                "settings-sync-pairing-light"
            },
            0,
            720,
        );
    }
}

pub(super) fn shoot_the_auto_hide_tabs_row_in_settings() {
    for dark in [false, true] {
        let mut shot = Shot::settings(
            Pane::Tabs,
            SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            |_| {},
        );
        shot.save(
            if dark {
                "settings-tabs-auto-hide-dark"
            } else {
                "settings-tabs-auto-hide-light"
            },
            0,
            420,
        );
    }
}

pub(super) fn shoot_the_import_window_for_a_browser_without_data() {
    let listed = |id: &str, name: &str| ardia_ui::host_data::ImportBrowser {
        id: id.into(),
        name: name.into(),
        profiles: vec![ardia_ui::host_data::ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: format!("/browsers/{id}"),
            is_default: true,
            ..Default::default()
        }],
        kinds: ["bookmarks", "history", "passwords", "cookies"]
            .map(str::to_owned)
            .to_vec(),
        needs_keychain: true,
        ..Default::default()
    };
    for dark in [false, true] {
        let mut cx = headless();
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            from_sync: false,
        });
        host.set_import_browsers(Some(vec![
            listed("chrome", "Google Chrome"),
            listed("arc", "Arc"),
            listed("firefox", "Firefox"),
        ]));
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                ardia_ui::import::request_source("helium", "Helium", cx);
                ardia_ui::open_import_window(shared, cx)
            })
            .expect("import opens");
        let mut shot = Shot {
            cx,
            host,
            window: WindowId::new("import"),
            handle,
        };
        shot.settle();
        shot.save(
            if dark {
                "import-missing-data-dark"
            } else {
                "import-missing-data-light"
            },
            0,
            600,
        );
    }
}

pub(super) fn shoot_the_save_passwords_note_in_settings() {
    use ardia_ui::settings::data::SettingsQuery;
    for appearance in ["light", "dark"] {
        let mut shot = Shot::settings(
            Pane::Profiles,
            SettingsPatch::new().set("appearance", appearance),
            |host| {
                let profile = ardia_state::ProfileId::from(
                    host.store().snapshot().settings.default_profile_id.clone(),
                );
                host.set_profile_flags(
                    profile.clone(),
                    ardia_ui::ProfileFlags {
                        passwords_offered: false,
                        ..ardia_ui::ProfileFlags::default()
                    },
                );
                host.set_settings_value(
                    SettingsQuery::Extensions(profile),
                    serde_json::json!({"extensions": [{"id": "icloud", "name": "iCloud Passwords",
                        "enabled": true, "permissions": [
                            "Communicate with cooperating native applications",
                            ardia_state::extension_rules::PRIVACY_WARNING],
                        "apis": ["nativeMessaging", "privacy"]}]}),
                );
            },
        );
        shot.cx
            .update_window(shot.handle, |root, _, cx| {
                let view = root
                    .downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("the settings view");
                view.update(cx, |view, cx| {
                    view.reveal("profiles.offerToSavePasswords", cx)
                });
            })
            .expect("the window is open");
        shot.settle();
        shot.save(&format!("settings-save-passwords-{appearance}"), 0, 2000);
    }
}

pub(super) fn shoot_settings_in_each_language() {
    for (language, query) in [("en", "downloads"), ("zh-Hans", "下载")] {
        for (pane, name) in [(Pane::General, "general"), (Pane::Tabs, "tabs")] {
            let mut shot = settings_shot(language, pane);
            shot.save(&format!("settings-{name}-{language}"), 0, 2000);
        }
        let mut shot = settings_shot(language, Pane::General);
        shot.cx
            .update_window(shot.handle, |root, _, cx| {
                let view = root
                    .downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("the settings view");
                view.update(cx, |view, cx| view.search_for(query, cx));
            })
            .expect("the window is open");
        shot.settle();
        shot.save(&format!("settings-search-{language}"), 0, 2000);
    }
    ardia_ui::i18n::set(ardia_ui::i18n::Locale::English);
}

pub(super) fn shoot_the_browser_window_in_each_language() {
    for language in ["en", "zh-Hans"] {
        let mut shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("appearance", "light")
                    .set("language", language),
                from_sync: false,
            });
            for url in ["https://example.com/news", "https://example.org/mail"] {
                host.store()
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(url.to_owned()),
                            ..NewTab::default()
                        },
                    })
                    .expect("a new tab");
            }
            host.store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab::default(),
                })
                .expect("a blank tab");
        });
        shot.save(&format!("browser-{language}"), 0, 2000);
    }
    ardia_ui::i18n::set(ardia_ui::i18n::Locale::English);
}

pub(super) fn shoot_the_theme_editor_hex_field_in_settings() {
    for dark in [false, true] {
        let mut shot = Shot::settings(
            Pane::Profiles,
            SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            |host| {
                let profile = host.store().snapshot().profile_order[0].clone();
                let mut theme =
                    ardia_theme::ProfileTheme::starting(ardia_theme::RgbaColor::hex(0x3B82F6));
                theme.look = theme.look.with_stop_color(
                    0,
                    ardia_theme::ThemeColor::from_rgba(ardia_theme::RgbaColor::hex(0xE0457B)),
                );
                host.dispatch(Action::UpdateProfile {
                    profile,
                    patch: ardia_state::actions::ProfilePatch {
                        theme: Some(Some(Arc::new(theme))),
                        ..ardia_state::actions::ProfilePatch::default()
                    },
                });
            },
        );
        let handle = shot.handle;
        let centre = shot
            .cx
            .update_window(handle, |_, window, _| {
                let size = window.viewport_size();
                Point::new(size.width * 0.6, size.height * 0.5)
            })
            .expect("the window is open");
        shot.cx
            .update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(gpui::ScrollEvent {
                        position: centre,
                        delta: gpui::ScrollDelta::Pixels(Point::new(gpui::px(0.), gpui::px(-450.))),
                        ..gpui::ScrollEvent::default()
                    }),
                    cx,
                );
            })
            .expect("the window is open");
        shot.settle();
        let height = shot
            .cx
            .update_window(handle, |_, window, _| {
                f32::from(window.viewport_size().height) as u32
            })
            .expect("the window is open");
        shot.save(
            if dark {
                "settings-theme-hex-dark"
            } else {
                "settings-theme-hex-light"
            },
            0,
            height,
        );
    }
}
