use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_engine::DownloadCommand;
use ardia_state::downloads::{Download, DownloadList, DownloadState, TrashRequest};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, TabId, WindowId};
use ardia_theme::layout::panel;
use ardia_theme::tokens::icon_button;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, FontWeight, IntoElement, MouseButton,
    ObjectFit, ParentElement, Pixels, Point, RenderOnce, SharedString, Styled, Window, anchored,
    deferred, div, img, prelude::*,
};

use super::history_model::{host_label, matches_query};
use super::links::{OpenMode, open_url};
use super::shell::{PAGE_WIDTH, empty_state, page_frame_with, page_header};
use crate::host::{HostCommand, NativeMenuItem, UiHost};
use crate::look::Palette;
use crate::primitives::controls::{
    ButtonKind, IconButton, MenuRow, PushButton, popover, progress_bar, search_box, separator,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::virtual_list::{self, VirtualItem, virtual_list};
use crate::window::chrome::Chrome;

pub const CARD_GAP: f32 = ardia_theme::tokens::space::XL;
pub const CARD_PAD: f32 = ardia_theme::tokens::space::XL;
pub const CARD_ICON: f32 = 36.0;
pub const CARD_TEXT_GAP: f32 = ardia_theme::tokens::space::XS;
pub const PROGRESS_HEIGHT: f32 = crate::primitives::shapes::PROGRESS_TRACK_HEIGHT;
pub const PROGRESS_TOP: f32 = 3.0;
pub const PROGRESS_MIN: f64 = 0.03;
pub const LIST_GAP: f32 = ardia_theme::tokens::space::M;
pub const LIST_END_PAD: f32 = 40.0;
pub const MENU_WIDTH: f32 = 220.0;
pub const FILE_ICON_GLYPH_SHARE: f32 = 0.62;
pub const CARD_HEIGHT: f32 = 86.0;

pub const TRASH: &str = if cfg!(target_os = "windows") {
    "Recycle Bin"
} else {
    "Trash"
};

pub const FILE_MANAGER: &str = crate::platform_copy::FILE_MANAGER;

pub use crate::popovers::downloads::awaits_keep;

pub fn format_bytes(bytes: f64) -> String {
    if bytes < 0.0 || !bytes.is_finite() {
        return String::new();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes, 0);
    while value >= 1000.0 && unit < units.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 {
        format!("{value:.1} {}", units[unit])
    } else {
        format!("{} {}", value.round(), units[unit])
    }
}

pub(crate) fn format_duration(seconds: f64) -> String {
    if seconds < 60.0 {
        format!("{} sec left", seconds.round().max(1.0))
    } else if seconds < 3600.0 {
        format!("{} min left", (seconds / 60.0).round())
    } else {
        format!("{} hr left", (seconds / 3600.0).round())
    }
}

pub fn danger_warning(download: &Download) -> &'static str {
    if download.url.starts_with("http:") {
        "Insecure download blocked"
    } else {
        "This type of file can harm your computer"
    }
}

pub fn download_status(download: &Download, exists: bool) -> String {
    match download.state {
        DownloadState::Finished if exists => format_bytes(if download.total > 0.0 {
            download.total
        } else {
            download.received
        }),
        DownloadState::Finished => "Deleted".into(),
        DownloadState::Failed => "Failed to Download".into(),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Downloading if awaits_keep(download) => danger_warning(download).into(),
        DownloadState::Downloading => {
            let progress = if download.total > 0.0 {
                format!(
                    "{} of {}",
                    format_bytes(download.received),
                    format_bytes(download.total)
                )
            } else {
                format_bytes(download.received)
            };
            if download.paused {
                return format!("{progress} — Paused");
            }
            if download.speed <= 0.0 {
                return progress;
            }
            let with_speed = format!("{progress}, {}/s", format_bytes(download.speed));
            if download.total > 0.0 {
                format!(
                    "{with_speed} — {}",
                    format_duration((download.total - download.received) / download.speed)
                )
            } else {
                with_speed
            }
        }
    }
}

pub use ardia_state::downloads::download_visible_in;
use ardia_state::downloads::private_session;

#[derive(Clone, PartialEq)]
struct WindowScope {
    incognito: bool,
    private: Option<String>,
    engine: String,
}

fn window_scope(state: &BrowserState, window: &WindowId) -> Option<WindowScope> {
    let shown = state.window(window.as_str())?;
    Some(WindowScope {
        incognito: shown.kind == WindowKind::Incognito,
        private: private_session(state, &shown.profile_id),
        engine: state.engine_profile(&shown.profile_id),
    })
}

#[derive(Clone)]
pub struct ShownDownloads {
    pub held: bool,
    pub items: Rc<[Download]>,
    pub keys: Rc<[SharedString]>,
    pub revision: u64,
}

struct ShownMemo {
    list: Arc<DownloadList>,
    scope: Option<WindowScope>,
    shown: ShownDownloads,
}

crate::window::forget::window_state! {
    static SHOWN: HashMap<WindowId, ShownMemo>;
}

pub fn shown_downloads(state: &BrowserState, window: &WindowId) -> ShownDownloads {
    let scope = window_scope(state, window);
    SHOWN.with(|cell| {
        let mut memos = cell.borrow_mut();
        if let Some(memo) = memos.get(window)
            && Arc::ptr_eq(&memo.list, &state.downloads)
            && memo.scope == scope
        {
            return memo.shown.clone();
        }
        let items: Rc<[Download]> = if scope.is_some() {
            state
                .downloads
                .items()
                .iter()
                .filter(|download| download_visible_in(state, download, window))
                .cloned()
                .collect()
        } else {
            Rc::from([])
        };
        let keys = items
            .iter()
            .map(|download| SharedString::from(download.id.to_string()))
            .collect();
        let shown = ShownDownloads {
            held: items.iter().any(awaits_keep),
            items,
            keys,
            revision: virtual_list::next_revision(),
        };
        if memos
            .get(window)
            .is_none_or(|memo| !Arc::ptr_eq(&memo.list, &state.downloads))
        {
            recheck_when_finished_changed(&state.downloads);
        }
        for download in shown.items.iter() {
            known_file(download);
        }
        memos.retain(|id, _| state.window(id.as_str()).is_some());
        memos.insert(
            window.clone(),
            ShownMemo {
                list: Arc::clone(&state.downloads),
                scope,
                shown: shown.clone(),
            },
        );
        shown
    })
}

pub use super::download_files::{
    MenuScope, after_file_probe, file_exists, forget_menu_requests, probe_files_after_draw,
    recheck_file, recheck_files, trash_request,
};
use super::download_files::{known_file, recheck_when_finished_changed};

pub fn newest_draggable_download(state: &BrowserState, window: &WindowId) -> Option<Download> {
    shown_downloads(state, window)
        .items
        .first()
        .filter(|download| crate::primitives::file_drag::draggable_download(download))
        .cloned()
}

pub fn trash_download(host: &dyn UiHost, request: TrashRequest, cx: &mut App) {
    let answer = host.move_to_trash(request.clone());
    let store = Arc::clone(host.store());
    cx.spawn(async move |_: &mut gpui::AsyncApp| {
        let moved = answer.await == Ok(true);
        recheck_file(request.path());
        if moved {
            let id = request.download.id.to_string();
            let _ = store.dispatch_if(Action::RemoveDownload { id }, |state| {
                request.still_names(state.downloads.get(request.download.id.as_str()))
            });
        }
    })
    .detach();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadMenuItem {
    WhenDone,
    Keep,
    Discard,
    Pause,
    Resume,
    Cancel,
    Open,
    Reveal,
    CopyLink,
    Remove,
    Trash,
}

pub fn download_menu_choice(id: &str) -> Option<DownloadMenuItem> {
    Some(match id {
        "whenDone" => DownloadMenuItem::WhenDone,
        "keep" => DownloadMenuItem::Keep,
        "discard" => DownloadMenuItem::Discard,
        "pause" => DownloadMenuItem::Pause,
        "resume" => DownloadMenuItem::Resume,
        "cancel" => DownloadMenuItem::Cancel,
        "open" => DownloadMenuItem::Open,
        "reveal" => DownloadMenuItem::Reveal,
        "copy" => DownloadMenuItem::CopyLink,
        "remove" => DownloadMenuItem::Remove,
        "trash" => DownloadMenuItem::Trash,
        _ => return None,
    })
}

pub fn download_menu(
    download: &Download,
    exists: bool,
    opens_when_done: bool,
) -> Vec<NativeMenuItem> {
    let downloading = download.state == DownloadState::Downloading;
    let file_exists = download.state == DownloadState::Finished && exists;
    let mut items = if awaits_keep(download) {
        vec![
            NativeMenuItem::new("keep", "Keep", "checkmark.circle"),
            NativeMenuItem::new("discard", "Discard", "xmark.circle"),
        ]
    } else if downloading {
        vec![
            NativeMenuItem::new("whenDone", "Open When Done", "").checked(opens_when_done),
            if download.paused {
                NativeMenuItem::new("resume", "Resume", "play")
            } else {
                NativeMenuItem::new("pause", "Pause", "pause")
            },
            NativeMenuItem::new("cancel", "Cancel", "xmark.circle"),
        ]
    } else {
        vec![
            NativeMenuItem::new("open", "Open", "arrow.up.forward.app").enabled(file_exists),
            NativeMenuItem::new("reveal", format!("Show in {FILE_MANAGER}"), "folder")
                .enabled(file_exists),
        ]
    };
    items.push(NativeMenuItem::separator());
    items.push(NativeMenuItem::new("copy", "Copy Link", "link"));
    items.push(NativeMenuItem::separator());
    items.push(
        NativeMenuItem::new("remove", "Remove from List", "minus.circle").enabled(!downloading),
    );
    if file_exists {
        items.push(NativeMenuItem::new(
            "trash",
            format!("Move to {TRASH}"),
            "trash",
        ));
    }
    items
}

pub struct DownloadsUi {
    pub search: Entity<TextInput>,
    pub menu: Option<(String, Point<Pixels>)>,
    filtered: Option<Filtered>,
}

struct Filtered {
    source_revision: u64,
    query: String,
    revision: u64,
    indices: Rc<[usize]>,
    items: Rc<[VirtualItem]>,
    clearable: bool,
}

impl DownloadsUi {
    fn filtered(&mut self, shown: &ShownDownloads, query: &str) -> &Filtered {
        let stale = self
            .filtered
            .as_ref()
            .is_none_or(|f| f.source_revision != shown.revision || f.query != query);
        if stale {
            let indices: Rc<[usize]> = shown
                .items
                .iter()
                .enumerate()
                .filter(|(_, download)| matches_query(query, &[&download.filename, &download.url]))
                .map(|(ix, _)| ix)
                .collect();
            let items = indices
                .iter()
                .map(|&ix| {
                    let height = if shown.items[ix].state == DownloadState::Downloading {
                        CARD_HEIGHT + PROGRESS_TOP + PROGRESS_HEIGHT + CARD_TEXT_GAP
                    } else {
                        CARD_HEIGHT
                    };
                    VirtualItem::new(shown.keys[ix].clone(), height)
                })
                .collect();
            self.filtered = Some(Filtered {
                source_revision: shown.revision,
                query: query.to_owned(),
                revision: virtual_list::next_revision(),
                indices,
                items,
                clearable: shown
                    .items
                    .iter()
                    .any(|download| download.state != DownloadState::Downloading),
            });
        }
        self.filtered.as_ref().expect("filtered downloads")
    }
}

fn list_key(window: &WindowId, tab: &TabId) -> SharedString {
    SharedString::from(format!("downloads-page:{window}:{tab}"))
}

#[derive(Clone)]
struct Ctx {
    tab: TabId,
    window: WindowId,
    host: Arc<dyn UiHost>,
    ui: Entity<DownloadsUi>,
    p: Palette,
}

impl Ctx {
    fn command(&self, id: &str, command: DownloadCommand) {
        self.host
            .send(HostCommand::Download(id.to_owned(), command));
    }

    fn remove(&self, id: &str) {
        self.host
            .dispatch(Action::RemoveDownload { id: id.to_owned() });
    }

    fn close_menu(&self, cx: &mut App) {
        forget_menu_requests(MenuScope::Page);
        self.ui.update(cx, |ui, cx| {
            ui.menu = None;
            cx.notify();
        });
    }

    fn run(&self, download: &Download, item: DownloadMenuItem, cx: &mut App) {
        self.close_menu(cx);
        let id = download.id.as_str();
        match item {
            DownloadMenuItem::WhenDone => self
                .host
                .send(HostCommand::ToggleOpenWhenDone(id.to_owned())),
            DownloadMenuItem::Trash => {
                if let Some(request) = trash_request(download) {
                    trash_download(self.host.as_ref(), request, cx);
                }
            }
            DownloadMenuItem::Keep => self.command(id, DownloadCommand::Keep),
            DownloadMenuItem::Discard | DownloadMenuItem::Cancel => {
                self.command(id, DownloadCommand::Cancel)
            }
            DownloadMenuItem::Pause => self.command(id, DownloadCommand::Pause),
            DownloadMenuItem::Resume => self.command(id, DownloadCommand::Resume),
            DownloadMenuItem::Open => self
                .host
                .send(HostCommand::OpenDownload(download.path.clone())),
            DownloadMenuItem::Reveal => self
                .host
                .send(HostCommand::RevealPath(download.path.clone())),
            DownloadMenuItem::CopyLink => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(download.url.clone()));
                ardia_telemetry::counts::count("url_copies_uncleaned");
            }
            DownloadMenuItem::Remove => self.remove(id),
        }
    }
}

#[derive(IntoElement)]
pub struct DownloadsPage {
    tab: TabId,
    window: WindowId,
    downloads: ShownDownloads,
    host: Arc<dyn UiHost>,
    p: Palette,
}

impl DownloadsPage {
    pub fn new(c: &Chrome, tab: &ardia_state::tabs::Tab) -> Self {
        DownloadsPage {
            tab: tab.id.clone(),
            window: tab.window_id.clone(),
            downloads: shown_downloads(c.state, &tab.window_id),
            host: Arc::clone(c.host),
            p: *c.p,
        }
    }
}

impl RenderOnce for DownloadsPage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let key = list_key(&self.window, &self.tab);
        let forget_key = key.clone();
        let ui = window.use_keyed_state(
            ElementId::Name(SharedString::from(format!("downloads-ui:{}", self.tab))),
            cx,
            move |_, cx| {
                virtual_list::forget(&forget_key);
                recheck_files();
                let style = InputStyle::palette(&p);
                let search = cx.new(|cx| {
                    let mut input = TextInput::new("Search downloads", cx);
                    input.set_style(style, cx);
                    input
                });
                cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Changed { .. }) {
                        cx.notify();
                    }
                })
                .detach();
                DownloadsUi {
                    search,
                    menu: None,
                    filtered: None,
                }
            },
        );
        let ctx = Ctx {
            tab: self.tab.clone(),
            window: self.window.clone(),
            host: Arc::clone(&self.host),
            ui: ui.clone(),
            p,
        };
        let search = ui.read(cx).search.clone();
        let query = search.read(cx).text().to_owned();
        let (revision, indices, items, clearable) = ui.update(cx, |ui, _| {
            let filtered = ui.filtered(&self.downloads, &query);
            (
                filtered.revision,
                Rc::clone(&filtered.indices),
                Rc::clone(&filtered.items),
                filtered.clearable,
            )
        });
        let action = clearable.then(|| {
            let clear = ctx.clone();
            let all = Rc::clone(&self.downloads.items);
            div()
                .debug_selector(|| "downloads-clear-all".into())
                .child(
                    PushButton::new("downloads-clear-all", "Clear All", &p).on_click(
                        move |_, _, _| {
                            for download in all.iter().filter(|download| !download.is_active()) {
                                clear.remove(download.id.as_str());
                            }
                        },
                    ),
                )
                .into_any_element()
        });
        let header = page_header("Downloads", Some(search_box(&p, None, search)), action, &p);
        let body = if indices.is_empty() {
            empty_state(
                Icon::ArrowDownCircle,
                if query.is_empty() {
                    "Files you download appear here"
                } else {
                    "No search results found"
                },
                &p,
            )
        } else {
            let handle = virtual_list::scroll_handle(key.clone());
            let all = Rc::clone(&self.downloads.items);
            let rows = virtual_list(key, &handle)
                .items_with(revision, items.len(), |ix| items[ix].clone())
                .gap(LIST_GAP)
                .render(|ix, _| download_card(&ctx, &all[indices[ix]]));
            div()
                .id("downloads-list")
                .debug_selector(|| "downloads-list".into())
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .child(
                    div()
                        .w_full()
                        .pt(px(ardia_theme::tokens::space::M))
                        .pb(px(LIST_END_PAD))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().w(px(PAGE_WIDTH - 32.)).max_w_full().child(rows)),
                )
                .into_any_element()
        };
        let menu = ui.read(cx).menu.clone().and_then(|(id, at)| {
            let download = self
                .downloads
                .items
                .iter()
                .find(|download| download.id.as_str() == id)?;
            Some(download_menu_popover(&ctx, download, at))
        });
        page_frame_with("downloads-page", header, body, menu)
    }
}

fn download_card(ctx: &Ctx, download: &Download) -> AnyElement {
    let p = ctx.p;
    let exists = file_exists(download);
    let done = download.state == DownloadState::Finished && exists;
    let blocked = awaits_keep(download);
    let downloading = download.state == DownloadState::Downloading;
    let progress = download.progress().unwrap_or(0.0).max(PROGRESS_MIN);
    let id = download.id.to_string();
    let name = if download.filename.is_empty() {
        SharedString::new_static("Preparing…")
    } else {
        SharedString::from(download.filename.clone())
    };
    let opened = ctx.clone();
    let source = download.url.clone();
    let file_icon = ctx.host.file_icon(
        if download.path.is_empty() {
            if download.filename.is_empty() {
                "file.bin"
            } else {
                &download.filename
            }
        } else {
            &download.path
        },
        CARD_ICON,
    );
    let menu_download = download.clone();
    let menu = ctx.clone();
    let menu_id = id.clone();
    let mut buttons: Vec<AnyElement> = Vec::new();
    if blocked {
        let keep = ctx.clone();
        let keep_id = id.clone();
        let discard = ctx.clone();
        let discard_id = id.clone();
        buttons.push(
            PushButton::new(
                SharedString::from(format!("download-keep:{id}")),
                "Keep",
                &p,
            )
            .on_click(move |_, _, _| keep.command(&keep_id, DownloadCommand::Keep))
            .into_any_element(),
        );
        buttons.push(
            PushButton::new(
                SharedString::from(format!("download-discard:{id}")),
                "Discard",
                &p,
            )
            .kind(ButtonKind::Destructive)
            .on_click(move |_, _, _| discard.command(&discard_id, DownloadCommand::Cancel))
            .into_any_element(),
        );
    } else if downloading {
        let toggle = ctx.clone();
        let toggle_id = id.clone();
        let paused = download.paused;
        let cancel = ctx.clone();
        let cancel_id = id.clone();
        buttons.push(
            PushButton::new(
                SharedString::from(format!("download-toggle:{id}")),
                if paused { "Resume" } else { "Pause" },
                &p,
            )
            .on_click(move |_, _, _| {
                toggle.command(
                    &toggle_id,
                    if paused {
                        DownloadCommand::Resume
                    } else {
                        DownloadCommand::Pause
                    },
                )
            })
            .into_any_element(),
        );
        buttons.push(
            PushButton::new(
                SharedString::from(format!("download-cancel:{id}")),
                "Cancel",
                &p,
            )
            .on_click(move |_, _, _| cancel.command(&cancel_id, DownloadCommand::Cancel))
            .into_any_element(),
        );
    } else if done {
        let reveal = ctx.clone();
        let reveal_path = download.path.clone();
        buttons.push(
            PushButton::new(
                SharedString::from(format!("download-reveal:{id}")),
                format!("Show in {FILE_MANAGER}"),
                &p,
            )
            .on_click(move |_, _, _| {
                reveal
                    .host
                    .send(HostCommand::RevealPath(reveal_path.clone()))
            })
            .into_any_element(),
        );
    }
    let remove = (!downloading).then(|| {
        let remove = ctx.clone();
        let remove_id = id.clone();
        IconButton::new(
            SharedString::from(format!("download-remove:{id}")),
            Icon::XMark,
            &p,
        )
        .size(icon_button::L)
        .glyph(icon_button::M.glyph)
        .tooltip("Remove from List", &p)
        .on_click(move |_, _, _| remove.remove(&remove_id))
    });
    let name_id = SharedString::from(format!("download-name:{id}"));
    let filename = if done {
        let path = download.path.clone();
        let host = ctx.host.clone();
        PushButton::link(name_id, name.clone(), move |_, _, _| {
            host.send(HostCommand::OpenDownload(path.clone()))
        })
    } else {
        div().id(name_id).child(name.clone())
    };
    div()
        .id(SharedString::from(format!("download-card:{id}")))
        .a11y(crate::primitives::a11y::Role::Group, name)
        .debug_selector(|| "download-card".into())
        .when(done, |this| {
            let drag_icon = ctx
                .host
                .file_icon(&download.path, crate::primitives::file_drag::FILE_DRAG_ICON);
            crate::primitives::file_drag::drags_file(this, &download.path, download.file, drag_icon)
        })
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(CARD_GAP))
        .p(px(CARD_PAD))
        .rounded(px(panel::RADIUS))
        .bg(p.group_box)
        .border(px(0.5))
        .border_color(p.group_stroke)
        .hover(move |style| style.bg(p.row_hover))
        .child(
            div()
                .flex_none()
                .size(px(CARD_ICON))
                .flex()
                .items_center()
                .justify_center()
                .when(!exists, |this| this.opacity(0.4))
                .child(match file_icon {
                    Some(image) => img(image)
                        .size(px(CARD_ICON))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => icon(Icon::Download, CARD_ICON * FILE_ICON_GLYPH_SHARE, p.icon)
                        .into_any_element(),
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(CARD_TEXT_GAP))
                .child(
                    filename
                        .truncate()
                        .text_size(px(crate::primitives::tokens::type_size::body()))
                        .line_height(px(crate::primitives::tokens::line_height::body()))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if exists { p.text } else { p.text_secondary })
                        .when(!exists, |this| this.line_through()),
                )
                .child(
                    PushButton::link(
                        SharedString::from(format!("download-source:{id}")),
                        SharedString::from(host_label(&download.url)),
                        move |_, _, _| {
                            open_url(
                                &opened.host,
                                &opened.window,
                                &opened.tab,
                                &source,
                                OpenMode::Foreground,
                            )
                        },
                    )
                    .truncate()
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .line_height(px(crate::primitives::tokens::line_height::small()))
                    .text_color(p.text_tertiary),
                )
                .when(downloading && !blocked, |this| {
                    this.child(div().mt(px(PROGRESS_TOP)).h(px(PROGRESS_HEIGHT)).child(
                        progress_bar(
                            progress as f32,
                            p.progress_track.opacity(0.4),
                            if download.paused {
                                p.text_tertiary
                            } else {
                                p.accent
                            },
                        ),
                    ))
                })
                .child(
                    div()
                        .truncate()
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .line_height(px(crate::primitives::tokens::line_height::small()))
                        .text_color(if blocked {
                            p.destructive
                        } else {
                            p.text_secondary
                        })
                        .child(download_status(download, exists)),
                ),
        )
        .children(buttons)
        .child(
            div()
                .debug_selector({
                    let id = id.clone();
                    move || format!("download-more-{id}")
                })
                .child(
                    IconButton::new(
                        SharedString::from(format!("download-more:{id}")),
                        Icon::Ellipsis,
                        &p,
                    )
                    .size(icon_button::L)
                    .glyph(crate::primitives::controls::ROW_GLYPH)
                    .tooltip("More actions", &p)
                    .on_click(move |event: &ClickEvent, window, cx| {
                        let at = event
                            .mouse_position()
                            .unwrap_or_else(|| window.mouse_position());
                        let id = menu_id.clone();
                        open_download_menu(&menu, &menu_download, at, cx);
                        let _ = id;
                    }),
                ),
        )
        .children(remove)
        .into_any_element()
}

fn open_download_menu(ctx: &Ctx, download: &Download, at: Point<Pixels>, cx: &mut App) {
    let ctx = ctx.clone();
    let shown = download.clone();
    after_file_probe(download, MenuScope::Page, cx, move |cx| {
        let still_here = ctx
            .host
            .store()
            .snapshot()
            .active_tab(ctx.window.as_str())
            .is_some_and(|tab| {
                tab.id == ctx.tab
                    && super::InternalPage::of(&tab.url)
                        .is_some_and(|page| page.kind() == super::PageKind::Downloads)
            });
        if still_here {
            show_download_menu(&ctx, &shown, at, cx)
        }
    });
}

fn show_download_menu(ctx: &Ctx, download: &Download, at: Point<Pixels>, cx: &mut App) {
    let items = download_menu(
        download,
        file_exists(download),
        ctx.host.opens_when_done(download.id.as_str()),
    );
    if let Some(answer) = ctx.host.show_menu(items) {
        let run = ctx.clone();
        let chosen = download.clone();
        let consent = ardia_telemetry::counts::consent_in_scope();
        cx.spawn(async move |cx: &mut gpui::AsyncApp| {
            if let Ok(Some(choice)) = answer.await
                && let Some(item) = download_menu_choice(&choice)
            {
                cx.update(|cx| {
                    ardia_telemetry::counts::counting_under(consent, || run.run(&chosen, item, cx))
                });
            }
        })
        .detach();
        return;
    }
    let id = download.id.to_string();
    ctx.ui.update(cx, |ui, cx| {
        ui.menu = Some((id, at));
        cx.notify();
    });
}

fn download_menu_popover(ctx: &Ctx, download: &Download, at: Point<Pixels>) -> AnyElement {
    let p = ctx.p;
    let exists = file_exists(download);
    let mut rows: Vec<AnyElement> = Vec::new();
    let items = download_menu(
        download,
        exists,
        ctx.host.opens_when_done(download.id.as_str()),
    );
    for entry in items {
        if entry.separator {
            rows.push(separator(&p).into_any_element());
            continue;
        }
        let Some(item) = download_menu_choice(&entry.id) else {
            continue;
        };
        let run = ctx.clone();
        let shown = download.clone();
        let glyph = match item {
            DownloadMenuItem::WhenDone => None,
            DownloadMenuItem::Keep => Some(Icon::Check),
            DownloadMenuItem::Discard | DownloadMenuItem::Cancel => Some(Icon::XMark),
            DownloadMenuItem::Pause => Some(Icon::Pause),
            DownloadMenuItem::Resume => Some(Icon::Play),
            DownloadMenuItem::Open => Some(Icon::ArrowUp),
            DownloadMenuItem::Reveal => Some(Icon::Folder),
            DownloadMenuItem::CopyLink => Some(Icon::Link),
            DownloadMenuItem::Remove => Some(Icon::Minus),
            DownloadMenuItem::Trash => Some(Icon::Trash),
        };
        let mut row = MenuRow::new(
            SharedString::from(format!("download-menu-{item:?}")),
            entry.title.clone(),
            &p,
        )
        .checked(entry.checked)
        .disabled(!entry.enabled)
        .on_click(move |_, _, cx| run.run(&shown, item, cx));
        if let Some(glyph) = glyph {
            row = row.icon(glyph);
        }
        rows.push(row.into_any_element());
    }
    let dismiss = ctx.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(
            div()
                .id("download-menu-dismiss")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| dismiss.close_menu(cx)),
        )
        .child(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        popover("download-menu", p.glass, MENU_WIDTH, &p)
                            .debug_selector(|| "download-menu".into())
                            .occlude()
                            .children(rows),
                    ),
            )
            .with_priority(2),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::download_files::settle_file_probes_now;
    use ardia_state::DownloadId;

    fn download(state: DownloadState) -> Download {
        Download {
            id: DownloadId::new("d"),
            url: "https://files.example/a.zip".into(),
            filename: "a.zip".into(),
            path: "/nowhere/a.zip".into(),
            state,
            paused: false,
            dangerous: None,
            received: 2_500_000.0,
            total: 10_000_000.0,
            speed: 1_000_000.0,
            mime_type: String::new(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn statuses_read_like_the_old_app() {
        let mut active = download(DownloadState::Downloading);
        assert_eq!(
            download_status(&active, true),
            "2.5 MB of 10 MB, 1.0 MB/s — 8 sec left"
        );
        active.paused = true;
        assert_eq!(download_status(&active, true), "2.5 MB of 10 MB — Paused");
        active.dangerous = Some(true);
        assert_eq!(
            download_status(&active, true),
            "This type of file can harm your computer"
        );
        let done = download(DownloadState::Finished);
        assert_eq!(download_status(&done, true), "10 MB");
        assert_eq!(download_status(&done, false), "Deleted");
        assert_eq!(
            download_status(&download(DownloadState::Failed), true),
            "Failed to Download"
        );
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(12_345.0), "12 KB");
    }

    #[test]
    fn menus_follow_the_download_state() {
        let active = download(DownloadState::Downloading);
        let menu = download_menu(&active, true, true);
        assert_eq!(menu[0].title, "Open When Done");
        assert!(menu[0].checked);
        assert_eq!(menu[1].id, "pause");
        let remove = menu.iter().find(|item| item.id == "remove").unwrap();
        assert!(!remove.enabled, "an active download can't be removed");
        assert!(menu.iter().all(|item| item.id != "trash"));
        let done = download(DownloadState::Finished);
        let menu = download_menu(&done, false, false);
        assert_eq!(
            download_menu_choice(&menu[0].id),
            Some(DownloadMenuItem::Open)
        );
        assert!(!menu[0].enabled, "a deleted file can't be opened");
        assert!(
            menu.iter().all(|item| item.id != "trash"),
            "a deleted file can't be trashed"
        );
        let kept = download_menu(&done, true, false);
        assert_eq!(
            kept.last().unwrap().title,
            if cfg!(target_os = "windows") {
                "Move to Recycle Bin"
            } else {
                "Move to Trash"
            }
        );
    }

    #[test]
    fn a_progress_tick_keeps_the_file_check_and_a_newly_finished_download_rechecks() {
        let dir = std::env::temp_dir().join(format!("ardia-download-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("kept.zip");
        let mut done = download(DownloadState::Finished);
        done.path = path.to_string_lossy().into_owned();
        let mut active = download(DownloadState::Downloading);
        active.id = DownloadId::new("active");
        let window = WindowId::new("no-window");
        let mut state = BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(Default::default()),
            0,
        );
        state.downloads = Arc::new(DownloadList::from_saved(vec![done.clone(), active.clone()]));
        shown_downloads(&state, &window);
        file_exists(&done);
        settle_file_probes_now();
        assert!(!file_exists(&done));
        std::fs::write(&path, b"x").expect("the file");
        active.received += 1.0;
        state.downloads = Arc::new(DownloadList::from_saved(vec![done.clone(), active.clone()]));
        shown_downloads(&state, &window);
        file_exists(&done);
        settle_file_probes_now();
        assert!(
            !file_exists(&done),
            "a progress tick doesn't look at the disk again"
        );
        let mut second = download(DownloadState::Finished);
        second.id = DownloadId::new("second");
        state.downloads = Arc::new(DownloadList::from_saved(vec![done.clone(), active, second]));
        shown_downloads(&state, &window);
        assert!(
            !file_exists(&done),
            "the row keeps what it knew while the disk is looked at off the UI thread"
        );
        settle_file_probes_now();
        assert!(
            file_exists(&done),
            "a newly finished download checks the files again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drawing_a_finished_download_never_looks_at_the_disk() {
        let mut gone = download(DownloadState::Finished);
        gone.id = DownloadId::new("gone");
        gone.path = std::env::temp_dir()
            .join(format!("ardia-never-there-{}.zip", std::process::id()))
            .to_string_lossy()
            .into_owned();
        assert!(
            file_exists(&gone),
            "a file nobody has looked for yet draws as present"
        );
        assert_eq!(
            download_status(&gone, file_exists(&gone)),
            format_bytes(gone.total)
        );
        assert!(trash_request(&gone).is_some());
        settle_file_probes_now();
        assert!(
            !file_exists(&gone),
            "the background probe strikes a missing file through"
        );
        assert_eq!(download_status(&gone, file_exists(&gone)), "Deleted");
        assert!(trash_request(&gone).is_none());
        let mut nowhere = gone;
        nowhere.path.clear();
        assert!(
            !file_exists(&nowhere),
            "a finished download without a path has no file"
        );
    }

    #[test]
    fn shown_downloads_lists_newest_first_for_live_and_saved_downloads() {
        let store = ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                0,
            ),
            ardia_state::ids::IdGen::with_launch("downloads-order"),
        );
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("window opens")
            .window
            .expect("window id");
        let mut state = (*store.snapshot()).clone();
        let make = |id: &str, name: &str, start_time: f64| {
            let mut d = download(DownloadState::Finished);
            d.id = DownloadId::new(id);
            d.filename = name.into();
            d.url = format!("https://files.example/{name}");
            d.path = format!("/nowhere/{name}");
            d.start_time = Some(start_time);
            d
        };
        let mut live = DownloadList::default();
        live.upsert(make("oldest", "oldest.zip", 1_000.0));
        live.upsert(make("newer", "newer.zip", 2_000.0));
        live.upsert(make("newest", "newest.zip", 3_000.0));
        state.downloads = Arc::new(live.clone());
        let shown = shown_downloads(&state, &window);
        let live_ids: Vec<&str> = shown.items.iter().map(|d| d.id.as_str()).collect();
        let live_keys: Vec<&str> = shown.keys.iter().map(|k| k.as_ref()).collect();
        assert_eq!(live_ids, ["newest", "newer", "oldest"]);
        assert_eq!(live_keys, ["newest", "newer", "oldest"]);

        state.downloads = Arc::new(DownloadList::from_saved(live.saved()));
        let saved = shown_downloads(&state, &window);
        let saved_names: Vec<&str> = saved.items.iter().map(|d| d.filename.as_str()).collect();
        assert_eq!(saved_names, ["newest.zip", "newer.zip", "oldest.zip"]);
    }

    #[gpui::test]
    fn only_present_finished_downloads_expose_an_openable_filename(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::InWindow;
        use gpui::accesskit::{Action as AxAction, Role};

        let browser = crate::tests::support::Browser::open(cx);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        for (name, state, file) in [
            ("saved.zip", DownloadState::Finished, path),
            ("missing.zip", DownloadState::Finished, ""),
            ("pending.zip", DownloadState::Downloading, path),
        ] {
            let mut item = download(state);
            item.id = DownloadId::new(name);
            item.filename = name.into();
            item.path = file.into();
            browser.upsert_download(cx, item);
        }
        browser.new_tab(cx, "ardia://downloads");
        browser.update(cx, |_, window, _| window.activate_a11y_for_tests());
        browser.redraw(cx);
        cx.in_window(browser.handle.into(), |_, window, cx| {
            let tree = window.a11y_tree_for_tests().expect("downloads tree");
            for label in ["saved.zip", "missing.zip", "pending.zip"] {
                assert!(
                    tree.nodes.iter().any(|(_, node)| {
                        node.role() == Role::Group && node.label() == Some(label)
                    }),
                    "missing download card {label}"
                );
            }
            let mut links = tree.nodes.iter().filter(|(_, node)| {
                node.role() == Role::Link && node.label().is_some_and(|name| name.ends_with(".zip"))
            });
            let (id, link) = links.next().expect("finished file link");
            assert_eq!(link.label(), Some("saved.zip"));
            assert!(links.next().is_none());
            window.perform_a11y_action_for_tests(*id, AxAction::Click, cx);
        });
        cx.run_until_parked();
        assert!(browser.host.calls().iter().any(|call| {
            matches!(call, crate::mock::HostCall::OpenDownload(opened) if opened == path)
        }));
    }

    #[gpui::test]
    fn the_downloads_page_renders_newest_download_above_older_ones(cx: &mut gpui::TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        for (id, start_time) in [("oldest", 1_000.0), ("newer", 2_000.0), ("newest", 3_000.0)] {
            let mut d = download(DownloadState::Finished);
            d.id = DownloadId::new(id);
            d.filename = format!("{id}.zip");
            d.url = format!("https://files.example/{id}.zip");
            d.path = format!("/nowhere/{id}.zip");
            d.start_time = Some(start_time);
            browser.act(
                cx,
                Action::UpsertDownload {
                    download: Box::new(d),
                },
            );
        }
        browser.new_tab(cx, "ardia://downloads");
        browser.redraw(cx);
        let newest = browser
            .bounds(cx, "download-more-newest")
            .expect("newest download card");
        let newer = browser
            .bounds(cx, "download-more-newer")
            .expect("newer download card");
        let oldest = browser
            .bounds(cx, "download-more-oldest")
            .expect("oldest download card");
        assert!(
            newest.top() < newer.top() && newer.top() < oldest.top(),
            "newest ({:?}) < newer ({:?}) < oldest ({:?})",
            newest.top(),
            newer.top(),
            oldest.top()
        );
    }
}
