use super::*;

pub(super) fn shoot_the_share_sheet_with_and_without_the_native_picker() {
    for look in ["light", "dark"] {
        for native in [false, true] {
            for (index, segment) in [(1usize, "windows"), (2usize, "screen")] {
                let mut tabs: Vec<TabId> = Vec::new();
                let mut shot = Shot::open(|host, window| {
                    tabs = titled_tabs(host, window, 1);
                    host.dispatch(Action::UpdateSettings {
                        patch: SettingsPatch::new().set("appearance", look),
                        from_sync: false,
                    });
                    host.set_native_display_picker(native);
                });
                shot.host.set_display_request(
                    &tabs[0],
                    ardia_ui::media::share::DisplayRequest {
                        id: format!("shot-{look}-{native}-{segment}"),
                        origin: "https://meet.example".into(),
                        frame_origin: "https://meet.example".into(),
                        audio: Some(ardia_ui::media::share::AudioOffer {
                            tab: true,
                            screen: true,
                            window: Some("application".into()),
                        }),
                        controller: false,
                    },
                );
                for _ in 0..10 {
                    shot.cx.advance_clock(std::time::Duration::from_millis(100));
                    shot.settle();
                }
                let strip = bounds_of(&mut shot, "share-segments");
                let third = strip.size.width / 3.0;
                press(
                    &mut shot,
                    gpui::point(
                        strip.origin.x + third * (index as f32 + 0.5),
                        strip.center().y,
                    ),
                );
                let state = if native { "native" } else { "notice" };
                save_around(
                    &mut shot,
                    &format!("share-{segment}-{state}-{look}"),
                    &["share-picker"],
                );
            }
        }
    }
}

pub(super) fn shoot_an_extension_popup_before_its_page_paints() {
    for look in ["light", "dark"] {
        let mut shot = Shot::open(|host, _| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", look),
                from_sync: false,
            });
        });
        shot.host.set_extension_popup(
            shot.window.clone(),
            Some(ardia_ui::host_data::ExtensionPopupView {
                extension_id: "popup".into(),
                anchor: None,
                name: "Popup".into(),
                view: None,
                size: (320.0, 400.0),
                content_scale: None,
                sized: true,
            }),
        );
        shot.redraw();
        for (moment, step) in [("rising", 60), ("shown", 600)] {
            ardia_ui::sidebar::motion_clock::advance(std::time::Duration::from_millis(step));
            shot.redraw();
            drawn_now(&mut shot, "extension-popup").expect("the popup is drawn");
            shot.save(&format!("extension-popup-{look}-{moment}"), 0, 480);
        }
    }
}

pub(super) fn shoot_adaptive_dark_mode_in_site_controls() {
    use ardia_ui::site::SitePanel;
    use ardia_ui::site::model::SiteBlocker;
    for (look, sites) in [
        ("light", serde_json::json!({})),
        ("dark", serde_json::json!({})),
        (
            "dark-on-for-site",
            serde_json::json!({"news.example": true}),
        ),
    ] {
        let mut tab = None;
        let mut shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("appearance", if look == "light" { "light" } else { "dark" })
                    .set("adaptiveDarkModeSites", sites.clone()),
                from_sync: false,
            });
            tab = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some("https://news.example/story".into()),
                        ..NewTab::default()
                    },
                })
                .expect("a new tab")
                .tab;
        });
        let tab = tab.expect("the news tab");
        shot.act(Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                title: Some("A story".into()),
                ..Default::default()
            },
        });
        shot.host.set_site_panel(
            tab,
            SitePanel {
                blocker: Some(SiteBlocker {
                    enabled: true,
                    allowed: false,
                }),
                ..SitePanel::default()
            },
        );
        shot.act(Action::SetPopover {
            window: shot.window.clone(),
            popover: Some(ardia_state::windows::Popover::SiteControls),
        });
        save_around(
            &mut shot,
            &format!("site-adaptive-dark-{look}"),
            &["site-controls"],
        );
    }
}

pub(super) fn shoot_the_address_bar_pencil_in_site_controls() {
    use ardia_ui::site::SitePanel;
    for look in ["light", "dark"] {
        let mut tab = None;
        let mut shot = Shot::open(|host, window| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", look),
                from_sync: false,
            });
            tab = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some("https://news.example/story".into()),
                        ..NewTab::default()
                    },
                })
                .expect("a new tab")
                .tab;
        });
        let tab = tab.expect("the news tab");
        shot.act(Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                title: Some("A story".into()),
                ..Default::default()
            },
        });
        shot.host.set_site_panel(tab, SitePanel::default());
        shot.act(Action::SetPopover {
            window: shot.window.clone(),
            popover: Some(ardia_state::windows::Popover::SiteControls),
        });
        save_around(
            &mut shot,
            &format!("site-address-bar-pencil-{look}"),
            &["site-controls"],
        );
    }
}

pub(super) fn shoot_the_address_bar_action_row_in_appearance_settings() {
    for dark in [false, true] {
        let mut shot = settings_shot("en", Pane::Appearance);
        shot.cx
            .update_window(shot.handle, |root, _, cx| {
                let view = root
                    .downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("the settings view");
                view.update(cx, |view, cx| {
                    view.reveal(ardia_ui::settings::destination::ADDRESS_BAR_ACTION_ROW, cx)
                });
            })
            .expect("the window is open");
        shot.settle();
        shot.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            from_sync: false,
        });
        let (top, height) = reveal(&mut shot, "popup:appearance.addressBarAction");
        shot.save(
            if dark {
                "settings-address-bar-action-dark"
            } else {
                "settings-address-bar-action-light"
            },
            top,
            height,
        );
    }
}

pub(super) fn shoot_adaptive_dark_mode_in_appearance_settings() {
    for dark in [false, true] {
        let mut shot = settings_shot("en", Pane::Appearance);
        shot.act(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", if dark { "dark" } else { "light" })
                .set("adaptiveDarkMode", dark),
            from_sync: false,
        });
        shot.save(
            if dark {
                "settings-appearance-adaptive-dark-dark"
            } else {
                "settings-appearance-adaptive-dark-light"
            },
            0,
            560,
        );
    }
}

pub(super) fn shoot_automatic_picture_in_picture_in_site_controls() {
    use ardia_ui::site::SitePanel;
    use ardia_ui::site::model::{AUTO_PIP, SiteBlocker, SiteSettings};
    for look in ["light", "dark"] {
        for (state, everywhere, site_off) in [
            ("on", true, false),
            ("off-for-site", true, true),
            ("off-everywhere", false, false),
        ] {
            let mut tab = None;
            let mut shot = Shot::open(|host, window| {
                host.dispatch(Action::UpdateSettings {
                    patch: SettingsPatch::new()
                        .set("appearance", look)
                        .set("autoPictureInPicture", everywhere),
                    from_sync: false,
                });
                tab = host
                    .store()
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some("https://www.youtube.com/watch?v=w63".into()),
                            ..NewTab::default()
                        },
                    })
                    .expect("a new tab")
                    .tab;
            });
            let tab = tab.expect("the video tab");
            shot.act(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    title: Some("A video".into()),
                    ..Default::default()
                },
            });
            shot.host.set_site_panel(
                tab,
                SitePanel {
                    video: true,
                    blocker: Some(SiteBlocker {
                        enabled: true,
                        allowed: false,
                    }),
                    settings: Some(SiteSettings::from_json(&serde_json::json!({
                        AUTO_PIP: {
                            "value": if site_off || !everywhere { "block" } else { "allow" },
                            "isDefault": !site_off
                        },
                        "sound": {"value": "allow", "isDefault": false}
                    }))),
                    ..SitePanel::default()
                },
            );
            shot.act(Action::SetPopover {
                window: shot.window.clone(),
                popover: Some(ardia_state::windows::Popover::SiteControls),
            });
            save_around(
                &mut shot,
                &format!("site-auto-pip-{state}-{look}"),
                &["site-controls"],
            );
            if state == "on" {
                let row = bounds_of(&mut shot, "site-auto-pip").center();
                press(&mut shot, row);
                save_around(
                    &mut shot,
                    &format!("site-auto-pip-menu-{look}"),
                    &["site-controls", "context-menu"],
                );
            }
        }
    }
}
