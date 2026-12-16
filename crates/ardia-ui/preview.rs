use anyhow::{Context, Result, bail};
use ardia_state::ntp_extras::{NtpExtras, RELEASE_NOTES, TelemetryChoice};
use ardia_state::windows::WindowKind;
use ardia_ui::msg::{FindMsg, MenuTarget, Msg};
use ardia_ui::onboarding::{Step, flow::Source};
use ardia_ui::window::browser_window::{PreviewAlert, PreviewPill};
use ardia_ui::{MockUiHost, OnboardingRecord, OpenWindowTarget, UiHost};
use gpui::AppContext;

#[derive(Debug, PartialEq)]
enum Preview {
    Browser,
    Tabs(ardia_state::model::TabLayout),
    Bookmarks,
    HoverCard,
    Gallery(Option<&'static str>, u32),
    Switcher,
    Report,
    ReportSheet,
    Live,
    Alert,
    Dialog,
    Menu,
    History,
    Find,
    Calibration,
    Settings,
    NewTab(NtpCard),
    Onboarding(Option<OnboardingRecord>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NtpCard {
    Ask,
    CheckIn,
    Postcard,
    Personalize,
}

impl NtpCard {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "ask" => Some(NtpCard::Ask),
            "check-in" => Some(NtpCard::CheckIn),
            "postcard" => Some(NtpCard::Postcard),
            "personalize" => Some(NtpCard::Personalize),
            _ => None,
        }
    }

    fn extras(self) -> NtpExtras {
        let shown = NtpExtras {
            existing_user: true,
            ..NtpExtras::default()
        };
        match self {
            NtpCard::Ask => NtpExtras {
                telemetry: TelemetryChoice {
                    sharing: false,
                    decided: false,
                    ask_done: false,
                },
                ..shown
            },
            NtpCard::CheckIn => NtpExtras {
                check_in: true,
                ..shown
            },
            NtpCard::Postcard => NtpExtras {
                release_notes: RELEASE_NOTES.first(),
                ..shown
            },
            NtpCard::Personalize => shown,
        }
    }
}

fn preview(args: &[String]) -> Result<Preview> {
    let (step, source) = match args {
        [name] if name == "bookmarks" => return Ok(Preview::Bookmarks),
        [name, layout] if name == "browser" && layout == "sidebar" => {
            return Ok(Preview::Tabs(ardia_state::model::TabLayout::Sidebar));
        }
        [name, layout] if name == "browser" && layout == "tabs" => {
            return Ok(Preview::Tabs(ardia_state::model::TabLayout::Top));
        }
        [name] if name == "browser" => return Ok(Preview::Browser),
        [name, card] if name == "browser" && card == "hover-card" => {
            return Ok(Preview::HoverCard);
        }
        [name] if name == "glass" => return Ok(Preview::Calibration),
        [name, rest @ ..] if name == "components" => {
            let (section, offset) = match rest {
                [section @ .., flag, offset] if flag == "--scroll" => (
                    section,
                    offset
                        .parse::<u32>()
                        .context("expected a nonnegative scroll offset")?,
                ),
                _ => (rest, 0),
            };
            let section = match section {
                [] => None,
                [key] => {
                    Some(ardia_ui::pages::preview_section(key).context("unknown gallery section")?)
                }
                _ => bail!("expected components [section] [--scroll pixels]"),
            };
            return Ok(Preview::Gallery(section, offset));
        }
        [name] if name == "switcher" => return Ok(Preview::Switcher),
        [name] if name == "report" => return Ok(Preview::Report),
        [name, sheet] if name == "report" && sheet == "sheet" => return Ok(Preview::ReportSheet),
        [name] if name == "live" => return Ok(Preview::Live),
        [name, alert] if name == "live" && alert == "alert" => return Ok(Preview::Alert),
        [name] if name == "dialog" => return Ok(Preview::Dialog),
        [name] if name == "menu" => return Ok(Preview::Menu),
        [name] if name == "history" => return Ok(Preview::History),
        [name] if name == "find" => return Ok(Preview::Find),
        [name] if name == "settings" => return Ok(Preview::Settings),
        [name] if name == "ntp" => return Ok(Preview::NewTab(NtpCard::Ask)),
        [name, card] if name == "ntp" => {
            return NtpCard::from_key(card)
                .map(Preview::NewTab)
                .with_context(|| {
                    format!(
                        "unknown New Tab card {card}, expected ask, check-in, postcard or personalize"
                    )
                });
        }
        [] => ("source", None),
        [step] => (step.as_str(), None),
        [step, source] => (step.as_str(), Some(source)),
        _ => bail!(
            "expected browser [hover-card | sidebar | tabs], components [section] [--scroll pixels], switcher, report [sheet], live [alert], dialog, menu, history, find, glass, settings, bookmarks, ntp [ask | check-in | postcard | personalize] or an onboarding step and optional source"
        ),
    };
    match Step::from_key(step) {
        Some(Step::Intro) if source.is_none() => return Ok(Preview::Onboarding(None)),
        Some(Step::Intro | Step::Plugins) | None => bail!("unsupported onboarding step {step}"),
        Some(_) => {}
    }
    if let Some(source) = source
        && Source::from_key(source).is_none()
    {
        bail!("unknown browser {source}");
    }
    Ok(Preview::Onboarding(Some(OnboardingRecord {
        step: Some(step.to_owned()),
        source: source.cloned(),
        ..Default::default()
    })))
}

fn stage_live(host: &MockUiHost, profile: ardia_state::ProfileId, alert: bool) {
    use ardia_state::live::{LiveFolderKind, LiveItem, LiveSourceId};
    use ardia_ui::live::{CalendarAccess, CalendarEvent, CalendarView};
    let mut live = ardia_state::live::LiveState::default();
    live.calendar.show_preview = true;
    live.calendar.show_time_to_next = true;
    let now = chrono::Utc::now().timestamp_millis();
    let events: Vec<_> = ["Design review", "Weekly planning", "Project sync"]
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let start = now + 120000 + index as i64 * 3600000;
            CalendarEvent {
                id: index.to_string(),
                occurrence: format!("review-{index}"),
                title: title.into(),
                start,
                end: start + 1800000,
                url: Some("https://meet.google.com/abc-defg-hij".into()),
                color: "#4676de".into(),
                ..Default::default()
            }
        })
        .collect();
    host.stage(|staged| {
        staged.calendar = Some(std::sync::Arc::new(CalendarView {
            access: CalendarAccess::FullAccess,
            alert: alert.then(|| events[0].clone()),
            events,
            ..Default::default()
        }))
    });
    let items = ["Design brief", "Release checklist", "Team roadmap"]
        .into_iter()
        .enumerate()
        .map(|(i, title)| LiveItem {
            id: i.to_string(),
            source: LiveSourceId::Gdrive,
            url: format!("https://docs.google.com/document/d/{i}"),
            title: title.into(),
            icon: None,
            section: None,
            subtitle: String::new(),
            updated_at: now,
            doc: None,
            pr: None,
        })
        .collect();
    let folder = live.create_folder(
        "team".into(),
        profile.as_str(),
        LiveFolderKind::Documents,
        Some(vec![LiveSourceId::Gdrive]),
        now,
    );
    live.update_folder(&folder, |f| f.name = "Team documents".into());
    live.status.remove(&folder);
    live.items.insert(folder, items);
    host.set_live(live);
}

fn open(preview: Preview, cx: &mut gpui::App) -> Result<()> {
    ardia_ui::bind_global_keybindings(cx);
    let host = MockUiHost::fresh();
    #[cfg(target_os = "macos")]
    if preview == Preview::Settings {
        host.enable_preview_popups();
    }
    let url = match preview {
        Preview::Calibration => Some(
            ardia_ui::InternalPage::Components {
                section: Some("calibration"),
            }
            .url(),
        ),
        Preview::Gallery(section, offset) => {
            if offset > 0 {
                let handle = gpui::ScrollHandle::new();
                handle.set_offset(gpui::point(gpui::px(0.), gpui::px(-(offset as f32))));
                cx.set_global(ardia_ui::pages::PreviewScroll(handle));
            }
            Some(ardia_ui::InternalPage::Components { section }.url())
        }
        Preview::History => Some(
            ardia_ui::InternalPage::History {
                query: String::new(),
            }
            .url(),
        ),
        Preview::Find | Preview::Report | Preview::ReportSheet => Some("https://ardia.dev/".into()),
        Preview::Bookmarks => Some(
            ardia_ui::InternalPage::Bookmarks {
                query: String::new(),
            }
            .url(),
        ),
        _ => None,
    };
    let window_id = host
        .open_window(WindowKind::Main, url.as_deref())
        .context("opening the in-memory browser")?;
    let profile = host
        .store()
        .snapshot()
        .window(window_id.as_str())
        .context("preview window")?
        .profile_id
        .clone();
    if preview == Preview::Switcher {
        host.dispatch(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("tabSwitcherOrder", "inOrder")
                .set("tabSwitcherView", "thumbnails"),
            from_sync: false,
        });
    }
    let layout = match preview {
        Preview::Tabs(layout) => Some(layout),
        Preview::Switcher | Preview::Live | Preview::Alert => {
            Some(ardia_state::model::TabLayout::Sidebar)
        }
        _ => None,
    };
    if let Some(layout) = layout {
        use ardia_state::{Action, NewTab, actions::PageUpdate, model::TabPin};
        host.dispatch(Action::SetTabLayout {
            window: Some(window_id.clone()),
            layout,
        });
        let mut tabs = [
            ("GitHub", "github.com", Some(TabPin::TILE), false),
            ("Calendar", "calendar.google.com", Some(TabPin::TILE), false),
            ("Inbox", "mail.google.com", Some(TabPin::TILE), false),
            ("Design library", "figma.com", Some(TabPin::Row), false),
            ("Focus playlist", "music.apple.com", None, true),
            ("Release notes", "ardia.dev", None, false),
            ("Apple Design", "developer.apple.com", None, false),
        ];
        if preview == Preview::Live {
            tabs.swap(0, 1);
        }
        for (title, domain, pin, audible) in tabs {
            let tab = host
                .store()
                .dispatch(Action::NewTab {
                    window: window_id.clone(),
                    tab: NewTab {
                        url: Some(format!("https://{domain}/")),
                        pin,
                        ..Default::default()
                    },
                })
                .context("create preview tab")?
                .tab
                .context("missing preview tab")?;
            host.dispatch(Action::UpdatePage {
                tab,
                update: PageUpdate {
                    title: Some(title.into()),
                    audible: Some(audible),
                    ..Default::default()
                },
            });
        }
    }
    match preview {
        Preview::Find => {
            let tab = host
                .store()
                .snapshot()
                .active_tab(window_id.as_str())
                .context("preview page")?
                .id
                .clone();
            host.dispatch(ardia_state::Action::SetFind {
                tab,
                find: ardia_state::tabs::FindState {
                    query: "Ardia".into(),
                    count: Some(5),
                    active: 2,
                    ..Default::default()
                },
            });
        }
        Preview::History => {
            for (title, url) in [
                (
                    "Apple Design Resources",
                    "https://developer.apple.com/design/resources/",
                ),
                ("Figma Community", "https://www.figma.com/community"),
                ("Ardia release notes", "https://ardia.dev/releases"),
                ("Rust documentation", "https://doc.rust-lang.org/"),
            ] {
                host.dispatch(ardia_state::Action::RecordVisit {
                    profile: profile.clone(),
                    url: url.into(),
                    title: title.into(),
                    favicon: None,
                });
            }
        }
        Preview::Dialog => host.set_extensions(
            ["Bitwarden", "React Developer Tools", "Dark Reader"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| ardia_ui::host_data::ExtensionItem {
                    id: format!("extension-{i}"),
                    name: name.into(),
                    enabled: true,
                    has_action: true,
                    action_enabled: true,
                    pinned: i == 0,
                    ..Default::default()
                })
                .collect(),
        ),
        Preview::Report | Preview::ReportSheet => {
            use ardia_ui::report::{
                ReportDraft,
                pill::RecordingPillView,
                state::{RecordingState, ReportView},
            };
            let mut view = ReportView {
                window: Some(window_id.clone()),
                page_address: Some("https://ardia.dev/".into()),
                system_line: "Ardia · macOS · Apple Silicon".into(),
                local_events: Some(24),
                can_record: true,
                draft: ReportDraft {
                    title: "Sidebar stays open after switching tabs".into(),
                    description:
                        "The sidebar remains visible when I switch to another tab in fullscreen."
                            .into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            if preview == Preview::Report {
                view.recording = RecordingState::Recording {
                    seconds: 42.,
                    include_pages: true,
                };
                let pill = cx.new(|_| RecordingPillView::new(host.clone()));
                cx.set_global(PreviewPill(pill));
            }
            host.set_report(Some(view));
        }
        Preview::Live | Preview::Alert => {
            stage_live(&host, profile.clone(), preview == Preview::Alert);
            if preview == Preview::Alert {
                cx.set_global(PreviewAlert);
            } else {
                ardia_ui::sidebar::hover_card::show_on_launch(cx);
            }
        }
        _ => {}
    }
    if let Preview::NewTab(card) = preview {
        host.stage(|staged| staged.ntp_extras = Some(card.extras()));
        if card == NtpCard::Personalize {
            ardia_ui::ntp::personalize::open_on_launch(cx);
        }
    }
    match preview {
        Preview::Bookmarks => {
            use ardia_ui::bookmarks_bar::{Panel, panel_key, ui_for};
            use ardia_ui::pages::bookmarks::edits;
            let store = host.store();

            host.dispatch(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("bookmarksBar", "always"),
                from_sync: false,
            });
            let folder =
                edits::add_folder_to_bar(store, &profile, "Design").context("Design folder")?;
            for (title, url) in [
                ("Apple Design", "https://developer.apple.com/design/"),
                ("Figma", "https://www.figma.com/"),
                ("Fonts", "https://fonts.google.com/"),
            ] {
                edits::add_url(store, &profile, &folder, None, title, url)
                    .context("design bookmark")?;
            }
            for (title, url) in [
                ("Ardia", "https://ardia.dev/"),
                ("GitHub", "https://github.com/"),
                ("MDN Web Docs", "https://developer.mozilla.org/"),
                ("Rust", "https://www.rust-lang.org/"),
            ] {
                edits::add_url_to_bar(store, &profile, title, url).context("bar bookmark")?;
            }
            let ui = ui_for(&window_id, cx);
            let handle = ardia_ui::open_browser_window(
                host,
                OpenWindowTarget {
                    window_id,
                    ..Default::default()
                },
                cx,
            )?;
            handle.update(cx, |_, window, _| {
                window.on_next_frame(move |_, cx| {
                    ui.update(cx, |ui, cx| {
                        if let Some(anchor) = ui.rect(&format!("bar:{folder}")) {
                            ui.open_panel(
                                Panel {
                                    key: panel_key(&folder, 0),
                                    parent: folder,
                                    from: 0,
                                    anchor,
                                    level: 0,
                                },
                                false,
                            );
                            cx.notify();
                        }
                    });
                })
            })?;
            Ok(handle)
        }
        Preview::HoverCard => {
            ardia_ui::sidebar::hover_card::show_on_launch(cx);
            ardia_ui::open_browser_window(
                host,
                OpenWindowTarget {
                    window_id,
                    ..Default::default()
                },
                cx,
            )
        }
        Preview::Browser
        | Preview::Tabs(_)
        | Preview::Calibration
        | Preview::Gallery(..)
        | Preview::History
        | Preview::Report
        | Preview::ReportSheet
        | Preview::Live
        | Preview::Alert
        | Preview::NewTab(_) => ardia_ui::open_browser_window(
            host,
            OpenWindowTarget {
                window_id,
                ..Default::default()
            },
            cx,
        ),
        Preview::Switcher | Preview::Dialog | Preview::Menu | Preview::Find => {
            let handle = ardia_ui::open_browser_window(
                host,
                OpenWindowTarget {
                    window_id: window_id.clone(),
                    ..Default::default()
                },
                cx,
            )?;
            let browser =
                ardia_ui::window::WindowRegistry::get(&window_id, cx).context("preview browser")?;
            browser.update(cx, |view, window, cx| {
                let msg = match preview {
                    Preview::Switcher => {
                        ardia_ui::sidebar::tab_switcher::step(
                            view.state(),
                            window_id.as_str(),
                            false,
                            std::time::Instant::now(),
                        );
                        cx.notify();
                        return;
                    }
                    Preview::Dialog => Msg::PinDialog(true),
                    Preview::Menu => Msg::Menu(Some((
                        MenuTarget::App,
                        gpui::point(gpui::px(220.), gpui::px(52.)),
                    ))),
                    Preview::Find => Msg::Find(FindMsg::OpenReplace),
                    _ => unreachable!(),
                };
                view.preview_message(msg, window, cx);
            })?;
            Ok(handle)
        }
        Preview::Settings => ardia_ui::open_settings_window(host, cx),
        Preview::Onboarding(record) => {
            if let Some(record) = record {
                host.save_onboarding(record);
            }
            ardia_ui::open_onboarding_window(host, cx)
        }
    }?;
    Ok(())
}

fn main() -> Result<()> {
    let preview = preview(&std::env::args().skip(1).collect::<Vec<_>>())?;
    #[cfg(target_os = "macos")]
    ardia_engine::macos::platform::install_background_guard_if_requested()?;
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            if let Err(error) = open(preview, cx) {
                eprintln!("ui-preview: {error:#}");
                std::process::exit(1);
            }
            cx.activate(true);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_modes_and_gallery_offsets() {
        let parse = |args: &str| {
            preview(
                &args
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
        };
        for (args, expected) in [
            ("switcher", Preview::Switcher),
            ("report", Preview::Report),
            ("report sheet", Preview::ReportSheet),
            ("live", Preview::Live),
            ("live alert", Preview::Alert),
            ("dialog", Preview::Dialog),
            ("menu", Preview::Menu),
            ("history", Preview::History),
            ("find", Preview::Find),
            (
                "components buttons --scroll 1200",
                Preview::Gallery(Some("Buttons"), 1200),
            ),
            ("components --scroll 450", Preview::Gallery(None, 450)),
        ] {
            assert_eq!(parse(args).unwrap(), expected);
        }
        for args in [
            "report unknown",
            "live unknown",
            "components --scroll -1",
            "components buttons --scroll",
            "history extra",
        ] {
            assert!(parse(args).is_err());
        }
    }

    #[test]
    fn tab_layout_previews_preserve_the_tabs_onboarding_step() {
        use ardia_state::model::TabLayout;
        for (name, layout) in [("sidebar", TabLayout::Sidebar), ("tabs", TabLayout::Top)] {
            assert_eq!(
                preview(&["browser".into(), name.into()]).unwrap(),
                Preview::Tabs(layout)
            );
        }
        assert!(matches!(
            preview(&["tabs".into()]),
            Ok(Preview::Onboarding(Some(_)))
        ));
    }

    #[test]
    fn glass_opens_calibration() {
        assert_eq!(preview(&["glass".into()]).unwrap(), Preview::Calibration);
    }

    #[test]
    fn bookmarks_opens_the_manager() {
        assert_eq!(preview(&["bookmarks".into()]).unwrap(), Preview::Bookmarks);
    }

    #[test]
    fn browser_hover_card_opens_the_browser_with_a_card_shown() {
        assert_eq!(
            preview(&["browser".into(), "hover-card".into()]).unwrap(),
            Preview::HoverCard
        );
        assert!(preview(&["browser".into(), "unknown".into()]).is_err());
    }

    #[test]
    fn components_opens_the_gallery_without_an_onboarding_source() {
        assert_eq!(
            preview(&["components".into()]).unwrap(),
            Preview::Gallery(None, 0)
        );
        assert!(preview(&["components".into(), "fresh".into()]).is_err());
    }

    #[test]
    fn replay_uses_the_same_onboarding_record_as_the_view() {
        let Preview::Onboarding(Some(record)) =
            preview(&["layout".into(), "fresh".into()]).unwrap()
        else {
            panic!("expected an onboarding record");
        };
        let host = MockUiHost::fresh();
        host.save_onboarding(record);
        let saved = host.onboarding_record().unwrap();
        assert_eq!(saved.step.as_deref(), Some("layout"));
        assert_eq!(saved.source.as_deref(), Some("fresh"));
        assert!(!saved.completed);
    }

    #[test]
    fn each_new_tab_card_preview_shows_that_card() {
        let shown = |args: &[&str]| match preview(
            &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        ) {
            Ok(Preview::NewTab(card)) => card.extras(),
            other => panic!("expected a New Tab preview, got {other:?}"),
        };
        let ask = shown(&["ntp"]);
        assert!(
            ask.telemetry_ask_due(false, false),
            "ntp shows the telemetry ask"
        );
        assert_eq!(shown(&["ntp", "ask"]), ask);
        assert!(shown(&["ntp", "check-in"]).check_in);
        assert!(shown(&["ntp", "postcard"]).release_notes.is_some());
        let personalize = shown(&["ntp", "personalize"]);
        assert!(!personalize.check_in && personalize.release_notes.is_none());
        assert!(preview(&["ntp".into(), "unknown".into()]).is_err());
    }

    #[test]
    fn unknown_inputs_do_not_silently_show_a_different_preview() {
        assert!(preview(&["unknown".into()]).is_err());
        assert!(preview(&["layout".into(), "unknown".into()]).is_err());
        assert!(preview(&["plugins".into()]).is_err());
    }
}
