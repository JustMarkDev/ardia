use super::*;

fn plugins_host(host: &MockUiHost) {
    use ardia_ui::host::{OfficialPlugin, OfficialPluginState, PluginDetail, PluginLine};
    use ardia_ui::plugins::disclosure::{
        AccessDisclosure, AccessItem, AccessToggle, Blast, ToggleState,
    };
    let path_line = "Puts the ardia command on your PATH so terminals, scripts and agents can run it even while Ardia is closed";
    host.set_official_plugins(
        Some(vec![OfficialPlugin {
            name: "cli".into(),
            title: "Command Line".into(),
            blurb: "Drive Ardia from your terminal or an agent.".into(),
            icon: "terminal.fill".into(),
            state: OfficialPluginState::Installed,
            version: Some("0.9.0".into()),
            update: None,
            example: Some("ardia tabs".into()),
        }]),
        None,
    );
    host.set_plugin_details(vec![
        PluginDetail {
            name: "cli".into(),
            title: "Command Line".into(),
            version: Some("0.9.0".into()),
            description: "Drive Ardia from your terminal or an agent.".into(),
            loads: true,
            official: true,
            programs: vec!["ardia".into()],
            consent: vec![
                PluginLine {
                    icon: "terminal".into(),
                    text: "Ardia control: the ardia command and programs you let in can use every tab and page, your signed-in sites, and uploads and downloads".into(),
                },
                PluginLine {
                    icon: "terminal".into(),
                    text: format!("Subprocesses: {path_line}"),
                },
            ],
            removable: true,
            ..PluginDetail::default()
        },
        PluginDetail {
            name: "tab-notes".into(),
            title: "Tab Notes".into(),
            version: Some("1.2.0".into()),
            description: "Notes for each tab, in a side panel.".into(),
            loads: true,
            active: true,
            enabled: true,
            status: Some("Running".into()),
            consent: vec![PluginLine {
                icon: "macwindow".into(),
                text: "Browser & Tabs: Tabs, layouts and live tab events".into(),
            }],
            removable: true,
            ..PluginDetail::default()
        },
    ]);
    host.set_plugin_programs(vec![ardia_ui::plugins::model::PluginPrograms {
        plugin: "cli".into(),
        title: "Command Line".into(),
        programs: vec!["ardia".into()],
        status: ardia_ui::plugins::model::ProgramsStatus::Linked {
            linked: vec!["ardia".into()],
            refused: vec![],
            bin_dir: "~/.local/bin".into(),
        },
    }]);
    host.set_access_disclosures(vec![AccessDisclosure {
        id: "cli".into(),
        title: "Command Line".into(),
        version: "0.9.0".into(),
        description: "Drive Ardia from your terminal or an agent.".into(),
        items: vec![AccessItem {
            blast: Blast::Subprocesses,
            detail: path_line.into(),
        }],
        toggles: vec![ToggleState {
            toggle: AccessToggle::Enabled,
            on: false,
            available: true,
        }],
        ..AccessDisclosure::default()
    }]);
}

pub(super) fn shoot_the_plugins_settings() {
    let open = |pane: Pane, look: &str| {
        Shot::settings(
            pane,
            SettingsPatch::new().set("appearance", look),
            plugins_host,
        )
    };
    for look in ["light", "dark"] {
        let mut list = open(Pane::Plugins, look);
        list.save(&format!("settings-plugins-list-{look}"), 0, 2000);
        let row = list
            .cx
            .update_window(list.handle, |_, window, _| {
                window.debug_bounds("official:cli")
            })
            .expect("the window is open")
            .expect("the Command Line row");
        press(
            &mut list,
            Point {
                x: row.origin.x + Pixels::from(120.0),
                y: row.center().y,
            },
        );
        list.save(&format!("settings-plugins-command-line-{look}"), 0, 2000);
        let mut advanced = open(Pane::Advanced, look);
        advanced
            .cx
            .update_window(advanced.handle, |root, _, cx| {
                let view = root
                    .downcast::<ardia_ui::settings::SettingsWindowView>()
                    .expect("the settings view");
                view.update(cx, |view, cx| view.reveal("advanced.automationRules", cx));
            })
            .expect("the window is open");
        advanced.settle();
        advanced.save(&format!("settings-advanced-automation-{look}"), 0, 2000);
    }
}

pub(super) fn shoot_the_control_pill() {
    for look in ["light", "dark"] {
        let mut shot = Shot::open(|host, _| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", look),
                from_sync: false,
            });
            host.stage(|staged| {
                staged.program_control = Some(ardia_ui::window::page_overlays::ProgramControl {
                    connected: true,
                    runs: 1,
                    caller: Some(ardia_ui::window::page_overlays::ControlCaller {
                        name: "Claude Code".into(),
                        app: None,
                        title: None,
                    }),
                    hidden: false,
                });
            });
        });
        shot.settle();
        shot.save(&format!("control-pill-{look}"), 0, 2000);
    }
}

struct ShotPanel(&'static str, gpui::Hsla);

impl gpui::Render for ShotPanel {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div()
            .size_full()
            .p(gpui::px(12.0))
            .flex()
            .flex_col()
            .gap(gpui::px(8.0))
            .child(gpui::div().text_size(gpui::px(13.0)).child(self.0))
            .child(
                gpui::div()
                    .h(gpui::px(48.0))
                    .rounded(gpui::px(8.0))
                    .bg(self.1),
            )
    }
}

pub(super) fn shoot_plugin_chrome_slots_and_docks() {
    use ardia_state::docks::DockEdge;
    use ardia_ui::chrome_slots::{self, Composition, Contribution, DockPanel, SlotId};
    use gpui::{AppContext, IntoElement, ParentElement, Styled};
    let mut shot = Shot::open(|host, window| {
        for n in 0..4 {
            let _ = host.store().dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(format!("https://example.com/page/{n}")),
                    background: true,
                    ..NewTab::default()
                },
            });
        }
    });
    shot.save("plugin-chrome-stock", 0, 820);
    let mut handles = Vec::new();
    for (edge, name, color) in [
        (DockEdge::Left, "Files", gpui::hsla(0.58, 0.6, 0.55, 0.5)),
        (DockEdge::Right, "Chat", gpui::hsla(0.75, 0.6, 0.6, 0.5)),
        (DockEdge::Right, "Notes", gpui::hsla(0.12, 0.7, 0.6, 0.5)),
        (DockEdge::Top, "Timeline", gpui::hsla(0.33, 0.5, 0.5, 0.5)),
        (DockEdge::Bottom, "Terminal", gpui::hsla(0.0, 0.0, 0.3, 0.6)),
    ] {
        handles.push(shot.cx.update(|cx| {
            let view = cx.new(|_| ShotPanel(name, color));
            chrome_slots::register_dock_panel(
                edge,
                DockPanel {
                    id: name.to_lowercase().into(),
                    title: name.into(),
                    owner: "shots".into(),
                    view: view.into(),
                },
                cx,
            )
        }));
    }
    handles.push(shot.cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "shots",
                SlotId::SidebarTabRow,
                Composition::Wrap,
                |_, inner| {
                    gpui::div()
                        .relative()
                        .children(inner)
                        .child(
                            gpui::div()
                                .absolute()
                                .top(gpui::px(12.0))
                                .right(gpui::px(36.0))
                                .size(gpui::px(8.0))
                                .rounded_full()
                                .bg(gpui::hsla(0.0, 0.8, 0.55, 1.0)),
                        )
                        .into_any_element()
                },
            ),
            cx,
        )
    }));
    shot.settle();
    shot.save("plugin-chrome-docked", 0, 820);
    let root = shot.cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("shots", SlotId::WindowRoot, Composition::Replace, |_, _| {
                gpui::div()
                    .size_full()
                    .p(gpui::px(10.0))
                    .flex()
                    .flex_row()
                    .gap(gpui::px(10.0))
                    .bg(gpui::hsla(0.6, 0.15, 0.12, 1.0))
                    .child(gpui::div().w(gpui::px(260.0)).h_full().relative().child(
                        chrome_slots::native_slot(Some(SlotId::SidebarRoot.as_str().into())),
                    ))
                    .child(
                        gpui::div()
                            .flex_1()
                            .h_full()
                            .rounded(gpui::px(12.0))
                            .bg(gpui::hsla(0.6, 0.1, 0.95, 1.0)),
                    )
                    .child(gpui::div().w(gpui::px(320.0)).h_full().child(
                        chrome_slots::native_slot(Some(SlotId::DockRight.as_str().into())),
                    ))
                    .into_any_element()
            }),
            cx,
        )
    });
    shot.settle();
    shot.save("plugin-chrome-root-replaced", 0, 820);
    shot.cx.update(|cx| {
        root.dispose(cx);
        for handle in handles {
            handle.dispose(cx);
        }
    });
    shot.settle();
    shot.save("plugin-chrome-restored", 0, 820);
}

struct FooterChip;

impl gpui::Render for FooterChip {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div()
            .h(gpui::px(30.0))
            .mt(gpui::px(5.0))
            .px(gpui::px(10.0))
            .flex()
            .items_center()
            .gap(gpui::px(8.0))
            .rounded(gpui::px(8.0))
            .bg(gpui::hsla(0.0, 0.0, 0.5, 0.14))
            .text_size(gpui::px(12.0))
            .child(
                gpui::div()
                    .size(gpui::px(8.0))
                    .rounded_full()
                    .bg(gpui::hsla(0.36, 0.65, 0.48, 1.0)),
            )
            .child("Focus timer · 24:59")
    }
}

fn save_sidebar_bottom(shot: &mut Shot, name: &str) {
    let image = shot
        .cx
        .capture_screenshot(shot.handle)
        .expect("an offscreen render");
    let viewport = shot
        .cx
        .update_window(shot.handle, |_, window, _| window.viewport_size())
        .expect("the window is open");
    let scale = image.width() as f32 / f32::from(viewport.width);
    let band = 240.0_f32.min(f32::from(viewport.height));
    let w = ((300.0 * scale) as u32).min(image.width());
    let h = ((band * scale) as u32).min(image.height());
    let y = image.height() - h;
    let crop = image::imageops::crop_imm(&image, 0, y, w, h).to_image();
    let dir = shots_dir();
    let label = shot_label();
    let path = dir.join(format!("{name}-{label}.png"));
    crop.save(&path).expect("the png is written");
    eprintln!("wrote {}", path.display());
}

pub(super) fn shoot_a_plugin_in_the_sidebar_footer() {
    use ardia_ui::chrome_slots::{self, Composition, SlotId, view_contribution};
    use gpui::AppContext;
    for (name, color) in [
        ("plugin-sidebar-footer-default", None),
        (
            "plugin-sidebar-footer-green",
            Some(ardia_theme::ProfileColor::Green),
        ),
    ] {
        let mut shot = Shot::open(|host, window| {
            titled_tabs(host, window, 4);
            if let Some(color) = color {
                let profile = host
                    .store()
                    .snapshot()
                    .window(window.as_str())
                    .map(|w| w.profile_id.clone())
                    .expect("the window's profile");
                host.dispatch(Action::UpdateProfile {
                    profile,
                    patch: ardia_state::ProfilePatch {
                        color: Some(color),
                        ..Default::default()
                    },
                });
            }
        });
        let mount = shot.cx.update(|cx| {
            let chip = cx.new(|_| FooterChip);
            chrome_slots::register(
                view_contribution(
                    "shots",
                    SlotId::SidebarFooter,
                    Composition::Append,
                    chip.into(),
                ),
                cx,
            )
        });
        shot.settle();
        save_sidebar_bottom(&mut shot, name);
        shot.cx.update(|cx| {
            mount.dispose(cx);
        });
        shot.settle();
    }
}
