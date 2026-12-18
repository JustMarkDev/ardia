use ardia_engine::DownloadCommand;
use ardia_state::Action;
use ardia_state::downloads::DownloadState;
use ardia_state::windows::Popover;

use super::downloads::{
    FALLBACK_SIDEBAR_LEFT, FALLBACK_TOP, PROGRESS_MIN, awaits_keep, button_rect, danger_warning,
    placement_for, show_all_msg, status_line,
};
use crate::msg::{MenuTarget, Msg};
use crate::pages::downloads::file_exists;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

#[derive(serde::Serialize)]
struct NativeRow {
    id: String,
    name: String,
    status: String,
    path: String,
    identity: Option<String>,
    progress: Option<f32>,
    #[serde(flatten)]
    held: Held,
    #[serde(flatten)]
    file: FileState,
}

#[derive(serde::Serialize)]
struct Held {
    paused: bool,
    blocked: bool,
    downloading: bool,
}

#[derive(serde::Serialize)]
struct FileState {
    done: bool,
    exists: bool,
}

#[derive(serde::Serialize)]
struct NativeList {
    items: Vec<NativeRow>,
    clearable: bool,
    clear: &'static str,
    all: &'static str,
}

pub fn native_wanted(c: &Chrome) -> crate::native_popover::Wanted {
    use crate::native_popover::{Edge, Wanted, envelope, menu_msg};
    use std::collections::HashMap;
    const CLEAR: &str = "downloads-clear";
    const ALL: &str = "downloads-all";
    let shown = crate::pages::downloads::shown_downloads(c.state, &c.window.id);
    let mut presses: HashMap<String, Vec<Msg>> = HashMap::new();
    let mut menus: HashMap<String, Vec<Msg>> = HashMap::new();
    let command = |id: &str, command: DownloadCommand| Msg::Download {
        id: id.to_owned(),
        command,
    };
    let items = shown
        .items
        .iter()
        .map(|download| {
            let id = download.id.to_string();
            let exists = file_exists(download);
            let done = download.state == DownloadState::Finished && exists;
            let blocked = awaits_keep(download);
            let downloading = download.state == DownloadState::Downloading;
            if done {
                presses.insert(
                    format!("open:{id}"),
                    vec![Msg::OpenDownload(download.path.clone())],
                );
                presses.insert(
                    format!("reveal:{id}"),
                    vec![Msg::Reveal(download.path.clone())],
                );
            }
            if blocked {
                presses.insert(
                    format!("keep:{id}"),
                    vec![command(&id, DownloadCommand::Keep)],
                );
                presses.insert(
                    format!("discard:{id}"),
                    vec![command(&id, DownloadCommand::Cancel)],
                );
            } else if downloading {
                let toggle = if download.paused {
                    DownloadCommand::Resume
                } else {
                    DownloadCommand::Pause
                };
                presses.insert(format!("toggle:{id}"), vec![command(&id, toggle)]);
                presses.insert(
                    format!("cancel:{id}"),
                    vec![command(&id, DownloadCommand::Cancel)],
                );
            }
            menus.insert(
                format!("row:{id}"),
                vec![menu_msg(MenuTarget::Download(id.clone()))],
            );
            let progress = if download.total > 0.0 {
                (download.received / download.total) as f32
            } else {
                0.0
            };
            NativeRow {
                name: if download.filename.is_empty() {
                    "Preparing…".to_owned()
                } else {
                    download.filename.clone()
                },
                status: if blocked {
                    danger_warning(download, true).to_owned()
                } else {
                    status_line(download, exists)
                },
                path: download.path.clone(),
                identity: download
                    .file
                    .map(|file| serde_json::to_string(&file).unwrap_or_default()),
                progress: (downloading && !blocked).then_some(progress.max(PROGRESS_MIN)),
                held: Held {
                    paused: download.paused,
                    blocked,
                    downloading,
                },
                file: FileState { done, exists },
                id,
            }
        })
        .collect();
    let clearable = shown
        .items
        .iter()
        .any(|d| d.state != DownloadState::Downloading);
    presses.insert(
        CLEAR.to_owned(),
        vec![
            Msg::TogglePopover(Popover::Downloads),
            Msg::Store(Action::ClearDownloads {
                window: Some(c.window.id.clone()),
            }),
        ],
    );
    presses.insert(
        ALL.to_owned(),
        vec![Msg::TogglePopover(Popover::Downloads), show_all_msg(c)],
    );
    let edge = if placement_for(c).bottom.is_some() {
        Edge::Above
    } else {
        Edge::Below
    };
    let anchor = button_rect(c).unwrap_or_else(|| {
        Rect::new(
            c.layout.width - FALLBACK_SIDEBAR_LEFT,
            FALLBACK_TOP,
            1.0,
            1.0,
        )
    });
    let body = NativeList {
        items,
        clearable,
        clear: CLEAR,
        all: ALL,
    };
    Wanted {
        popover: Popover::Downloads,
        json: envelope("downloads", c, anchor, edge, &body),
        presses,
        menus,
    }
}
