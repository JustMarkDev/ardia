use super::*;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::live::{LiveFolderKind, LiveState, PullRequestSection};
use ardia_ui::host::ExtensionCommand;
use ardia_ui::host_data::{ExtensionInstallView, ExtensionItem};
use ardia_ui::window::page_overlays::PageOverlay;

fn stage(appearance: &str, prepare: impl FnOnce(&MockUiHost, &WindowId)) -> Shot {
    Shot::open(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", appearance)
                .set("tabLayout", "sidebar"),
            from_sync: false,
        });
        prepare(host, window);
    })
}

fn dialogs() {
    let mut shot = stage("light", |host, window| {
        host.set_extension_install(
            window.clone(),
            ExtensionInstallView {
                request_id: "demo".into(),
                name: "Reader".into(),
                kind: "install".into(),
                icon: None,
                permissions: vec![
                    "Read your browsing history".into(),
                    "Manage your bookmarks".into(),
                ],
            },
        );
    });
    shot.save("install", 0, 960);
    let mut shot = stage("light", |host, window| {
        host.set_extensions(
            ["Reader", "Color Picker", "Page Notes"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| ExtensionItem {
                    id: format!("ext-{i}"),
                    name: name.into(),
                    enabled: true,
                    pinned: i == 0,
                    has_action: true,
                    ..Default::default()
                })
                .collect(),
        );
        host.extension_command(ExtensionCommand::SetPinDialog {
            window: window.clone(),
            open: true,
        });
    });
    shot.save("pin", 0, 960);
    let mut shot = stage("dark", |host, window| {
        let tab = host
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .unwrap()
            .id
            .clone();
        host.set_page_overlay(
            tab,
            PageOverlay {
                unresponsive: true,
                ..Default::default()
            },
        );
    });
    shot.save("unresponsive", 0, 960);
}

fn pages() {
    for (page, appearance, selection) in [
        ("history", "light", Some("history-check-0")),
        ("bookmarks", "dark", Some("bookmark-row:Field Notes")),
        ("downloads", "light", None),
    ] {
        let mut shot = stage(appearance, |host, window| {
            let profile = host
                .store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .profile_id
                .clone();
            for (site, title) in [
                ("journal", "Field Notes"),
                ("atlas", "City Atlas"),
                ("studio", "Studio Library"),
            ] {
                let url = format!("https://{site}.example/");
                host.dispatch(Action::RecordVisit {
                    profile: profile.clone(),
                    url: url.clone(),
                    title: title.into(),
                    favicon: None,
                });
                edits::add_url_to_bar(host.store(), &profile, title, &url).unwrap();
            }
            if page == "downloads" {
                for (id, name) in [("d1", "Research notes.pdf"), ("d2", "Sketches.zip")] {
                    host.dispatch(Action::UpsertDownload {
                        download: Box::new(finished(id, name)),
                    });
                }
            }
            host.dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(format!("ardia://{page}")),
                    ..Default::default()
                },
            });
        });
        if let Some(selector) = selection {
            let at = bounds_of(&mut shot, selector).center();
            shot.pointer(at);
            click(&mut shot, at, 1);
            shot.settle();
            let action = if page == "history" {
                "history-delete-selection"
            } else {
                "bookmarks-delete"
            };
            assert!(drawn(&mut shot, action).is_some(), "{page} selection");
        }
        shot.save(page, 0, 650);
    }
}

fn live() {
    let mut shot = stage("dark", |host, window| {
        let profile = host
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .profile_id
            .clone();
        let mut live = LiveState::default();
        let folder = live.create_folder(
            "projects".into(),
            profile.as_str(),
            LiveFolderKind::PullRequests,
            None,
            0,
        );
        live.update_folder(&folder, |f| {
            f.collapsed = false;
            f.after = Some(None);
        });
        let item = drag_and_drop::stacked_pr(
            812,
            "Refresh the setup guide",
            PullRequestSection::Review,
            ("docs", "main"),
        );
        let id = item.id.clone();
        live.apply_fetch(
            &folder,
            vec![item],
            &Default::default(),
            1,
            &Default::default(),
            &Default::default(),
        );
        live.mark_unread(&folder, &id);
        host.set_live(live);
        let tab = host
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .unwrap()
            .id
            .clone();
        host.dispatch(Action::UpdatePage {
            tab,
            update: ardia_state::actions::PageUpdate {
                can_go_back: Some(true),
                ..Default::default()
            },
        });
    });
    let at = bounds_of(&mut shot, "toolbar-reload").center();
    shot.pointer(at);
    shot.save("toolbar", 0, 220);
    let at = bounds_of(&mut shot, "live-item-row").center();
    shot.pointer(at);
    shot.cx.advance_clock(std::time::Duration::from_secs(1));
    shot.settle();
    shot.save("live", 0, 600);
}

pub(super) fn shoot() {
    dialogs();
    pages();
    live();
}
fn finished(id: &str, name: &str) -> Download {
    Download {
        id: ardia_state::DownloadId::new(id),
        url: format!("https://files.example/{name}"),
        filename: name.into(),
        path: format!("/nowhere/{name}"),
        state: DownloadState::Finished,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}
