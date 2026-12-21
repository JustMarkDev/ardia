use super::*;

pub(super) fn shoot_pip_caption_settings() {
    for appearance in ["light", "dark"] {
        let mut shot = Shot::settings(
            Pane::Tabs,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("pipCaptionSize", 109),
            |_| {},
        );
        let (top, _) = reveal(&mut shot, "setting:tabs.pipCaptions");
        let header = bounds_of(&mut shot, "setting:tabs.pipCaptions");
        let preview = bounds_of(&mut shot, "pip-caption-preview");
        assert!(header.bottom() <= preview.top());
        assert_eq!(header.center().x, preview.center().x);
        assert!(preview.size.width > header.size.width * 0.9);
        shot.save(&format!("pip-caption-settings-{appearance}"), top, 480);
    }
}

pub(super) fn shoot_the_look_previews_per_profile_color() {
    use ardia_theme::ProfileColor;
    for appearance in ["light", "dark"] {
        for color in [ProfileColor::Plum, ProfileColor::Blue, ProfileColor::Green] {
            let mut shot = Shot::settings(
                Pane::Appearance,
                SettingsPatch::new().set("appearance", appearance),
                |_| {},
            );
            ardia_ui::look::note_liquid_glass_available(true);
            let profile = shot.host.store().snapshot().last_active_profile();
            shot.host.dispatch(Action::UpdateProfile {
                profile,
                patch: ardia_state::actions::ProfilePatch {
                    color: Some(color),
                    ..Default::default()
                },
            });
            shot.host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("interfaceStyle", "glass"),
                from_sync: false,
            });
            shot.settle();
            bounds_of(&mut shot, "setting:appearance.interfaceStyle");
            shot.save(
                &format!("look-previews-{appearance}-{}", color.key()),
                0,
                620,
            );
        }
    }
}

pub(super) fn shoot_new_tab_command_bar() {
    for appearance in ["light", "dark"] {
        let mut shot = Shot::settings(
            Pane::Appearance,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("newTabOpens", "commandBar")
                .set("newTabCommandBar", "compact"),
            |_| {},
        );
        shot.cx
            .update_window(shot.handle, |root, _, cx| {
                root.downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("settings")
                    .update(cx, |view, cx| {
                        view.reveal("appearance.commandBarShowPinned", cx)
                    });
            })
            .expect("settings open");
        shot.settle();
        ardia_ui::sidebar::motion_clock::advance(std::time::Duration::from_secs(1));
        shot.settle();
        let popup = bounds_of(&mut shot, "setting:appearance.newTabOpens");
        let pinned = bounds_of(&mut shot, "setting:appearance.commandBarShowPinned");
        let top = (f32::from(popup.top()) - 25.0).max(0.0) as u32;
        let bottom = f32::from(pinned.bottom()).ceil() as u32;
        shot.save(
            &format!("new-tab-command-bar-{appearance}"),
            top,
            bottom - top,
        );
    }
}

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

fn reveal_setting(shot: &mut Shot, id: &str) {
    shot.cx
        .update_window(shot.handle, |root, _, cx| {
            root.downcast::<ardia_ui::settings::SettingsWindowView>()
                .expect("the settings view")
                .update(cx, |view, cx| view.reveal(id, cx));
        })
        .expect("the window is open");
    shot.settle();
}

pub(super) fn shoot_the_open_links_in_apps_row_in_settings() {
    for dark in [false, true] {
        let mut shot = Shot::settings(
            Pane::Tabs,
            SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            |_| {},
        );
        reveal_setting(&mut shot, "tabs.openLinksInApps");
        let (top, height) = reveal(&mut shot, "setting:tabs.openLinksInApps");
        shot.save(
            if dark {
                "settings-open-links-in-apps-dark"
            } else {
                "settings-open-links-in-apps-light"
            },
            top.saturating_sub(120),
            height + 240,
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
        reveal_setting(&mut shot, "profiles.offerToSavePasswords");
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
        let at = bounds_of(&mut shot, "theme-pad").center();
        right_click(&mut shot, at);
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

pub(super) fn shoot_middle_click_autoscroll_in_settings() {
    for appearance in ["light", "dark"] {
        let mut shot = Shot::settings(
            Pane::Shortcuts,
            SettingsPatch::new().set("appearance", appearance),
            |_| {},
        );
        shot.cx
            .update_window(shot.handle, |root, _, cx| {
                let view = root
                    .downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("the settings view");
                view.update(cx, |view, cx| {
                    view.search_for("autoscroll", cx);
                    view.preview_selected(cx);
                });
            })
            .expect("the window is open");
        shot.settle();
        let (top, height) = reveal(&mut shot, "setting:shortcuts.middleClickAutoscroll");
        let (top, height) = (0, top + height);
        shot.save(
            &format!("middle-click-autoscroll-off-{appearance}"),
            top,
            height,
        );
        let at = bounds_of(&mut shot, "toggle:middleClickAutoscroll").center();
        click(&mut shot, at, 1);
        shot.settle();
        assert!(
            shot.host
                .store()
                .snapshot()
                .settings
                .middle_click_autoscroll
        );
        shot.save(
            &format!("middle-click-autoscroll-on-{appearance}"),
            top,
            height,
        );
    }
}
