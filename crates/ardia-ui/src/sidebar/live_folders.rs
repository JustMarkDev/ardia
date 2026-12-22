use crate::primitives::controls::TabControl;
pub mod glyphs;
pub mod rows;

use crate::sidebar::group_list::panel::now_millis;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ardia_state::settings::LiveFolderIcon;
use ardia_state::tabs::Tab;
use ardia_state::{Action, GroupId, TabId};
use ardia_theme::layout::sidebar;
use ardia_theme::motion::{CubicBezier, duration, ease_out_cubic};
use gpui::{
    AnyElement, App, FontWeight, Global, Hsla, IntoElement, MouseButton, ParentElement, Pixels,
    Point, RenderOnce, SharedString, Styled, Window, div, prelude::*,
};

use crate::icon_picker::symbols::SymbolWeight;
use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{IconButton, badge};
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::icons::Icon;
use crate::primitives::tokens::{line_height, space, type_size};
use crate::primitives::unread::{UNREAD_DOT, unread_dot};
use crate::scale::px;
use crate::sidebar::group_list::motion::group_ui;
use crate::sidebar::group_list::{
    FoldMember, GroupBlock, TITLE_GAP, TITLE_TRAILING, folder_or_icon, group_surface,
    group_title_color,
};
use crate::sidebar::motion_clock;
use crate::sidebar::row_look;
use crate::sidebar::tab_row::{row_id, tab_row};
use crate::window::chrome::Chrome;
use ardia_theme::tokens::icon_button;
pub use glyphs::{
    Glyph, REFRESH_ARROW_RING_OFFSET, SPINNER_BOX, SPINNER_GLYPH, badge_look, completion_glyph,
    glyph, refresh_arrow_spinner, refresh_spinner, sf,
};
use rows::{
    Completion, Folder, FolderData, Item, Note, Row, Section, active_live_tab, entry_anchor,
    folder_note, folder_rows, item_tab, keep_key, place_live, pr_badge, service_icon,
    stack_tab_open, status_text, strays, updating,
};

pub const PAD: f32 = ardia_theme::tokens::space::XXS;
pub const BOX_PAD: f32 = PAD + sidebar::GROUP_BORDER;
pub const SECTION_HEIGHT: f32 = 22.0;
pub const NOTE_HEIGHT: f32 = 28.0;
pub const MORE_HEIGHT: f32 = 26.0;
pub const STACK_HEIGHT: f32 = 26.0;
pub const STACK_LIFT: f32 = 1.5;
pub const TEXT_GAP: f32 = ardia_theme::tokens::space::S;
pub const COMPLETED_HEIGHT: f32 = 24.0;
pub const STACK_INDENT: f32 = space::ML;
pub const UNREAD_DOT_LEFT: f32 = 2.0;
pub const SLOT: f32 = icon_button::S.box_size;
pub const SPINNER_PERIOD_MS: u64 = 900;
pub const LIVE_FOLD: Duration = duration::LONG;
pub const ICON_POP: Duration = duration::SLOW;
const LIVE_FOLD_FINISH_GUARD: Duration = Duration::from_millis(20);
pub const CAPTION_LINE: f32 = ardia_theme::tokens::TypeSize::Caption.base_line_height();

#[derive(Clone, Debug, PartialEq)]
pub enum LiveCommand {
    ToggleFolder {
        folder: String,
        collapsed: bool,
    },
    Refresh {
        folder: String,
    },
    FixError {
        folder: String,
    },
    ShowAll {
        folder: String,
        section: rows::Section,
    },
    ToggleStack {
        stack: String,
    },
    HideStack {
        folder: String,
        stack: String,
    },
    HideItems {
        folder: String,
        items: Vec<String>,
    },
    OpenItem {
        folder: String,
        item: String,
        background: bool,
    },
    FolderMenu {
        folder: String,
        at: Point<Pixels>,
    },
    ItemMenu {
        folder: String,
        item: String,
        tab: Option<TabId>,
        at: Point<Pixels>,
    },
}

pub type LiveSink = Rc<dyn Fn(LiveCommand, &mut Window, &mut App)>;

type ClickFn = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

pub use crate::live::card::LiveColors;

pub fn live_colors(c: &Chrome) -> LiveColors {
    crate::live::card::live_colors(c.p)
}

pub fn live_folder_icon(c: &Chrome, folder: &Folder, open: bool) -> AnyElement {
    if c.state.settings.live_folder_icon != LiveFolderIcon::Service {
        return folder_or_icon(
            c,
            &format!("livefolder|{}", folder.id),
            folder.icon.as_deref(),
            folder.color,
            open,
        );
    }
    let (site, own) = service_icon(folder);
    let favicon = c.resolve_page_favicon(
        favicon_of(site, None, own.as_deref(), ""),
        site,
        &c.window.profile_id,
    );
    render_favicon(&favicon, c.look.icon_points(sidebar::ROW_FAVICON), c.p)
}

pub(crate) const LIVE_STARTS_KEPT: usize = 1024;

struct LiveClock {
    first_seen: HashMap<(String, String), Instant>,
    prune_above: usize,
}

impl Default for LiveClock {
    fn default() -> Self {
        LiveClock {
            first_seen: HashMap::new(),
            prune_above: LIVE_STARTS_KEPT,
        }
    }
}

impl LiveClock {
    fn first_seen(&mut self, key: (String, String)) -> Instant {
        if let Some(start) = self.first_seen.get(&key) {
            return *start;
        }
        let start = motion_clock::now();
        self.first_seen.insert(key, start);
        if self.first_seen.len() > self.prune_above {
            self.first_seen
                .retain(|_, start| motion_clock::since(*start) <= rows::COMPLETION_WINDOW);
            self.prune_above = (2 * self.first_seen.len()).max(LIVE_STARTS_KEPT);
        }
        start
    }
}

impl Global for LiveClock {}

#[derive(IntoElement)]
pub(crate) struct HoverSwap {
    pub(crate) key: GroupId,
    pub(crate) rest: Option<AnyElement>,
    pub(crate) over: Option<AnyElement>,
}

impl RenderOnce for HoverSwap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::sidebar::group_list::motion::unhover_on_mount(&self.key, window, cx);
        let ui = group_ui(window, cx);
        let hovered = ui.innermost(&self.key);
        let (shown, moving) = ui.box_opacity(&self.key, hovered);
        if moving {
            window.request_animation_frame();
        }
        div()
            .relative()
            .flex_none()
            .min_w(px(SLOT))
            .h_full()
            .flex()
            .items_center()
            .justify_end()
            .children(self.rest.map(|rest| div().opacity(1.0 - shown).child(rest)))
            .children(self.over.filter(|_| shown > 0.0).map(|over| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .opacity(shown)
                    .child(over)
            }))
    }
}

#[derive(IntoElement)]
struct CompletingRow {
    key: (String, String),
    row: AnyElement,
}

impl RenderOnce for CompletingRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let start = cx.default_global::<LiveClock>().first_seen(self.key);
        let delay = rows::COMPLETION_WINDOW.saturating_sub(LIVE_FOLD + LIVE_FOLD_FINISH_GUARD);
        let elapsed = motion_clock::since(start);
        let fold = if elapsed <= delay {
            1.0
        } else {
            let t = (elapsed - delay).as_secs_f64() / LIVE_FOLD.as_secs_f64();
            1.0 - ease_out_cubic(t) as f32
        };
        if fold > 0.0 {
            window.request_animation_frame();
        }
        div()
            .flex_none()
            .h(px(sidebar::row_height() * fold))
            .opacity(fold)
            .overflow_hidden()
            .child(self.row)
    }
}

#[derive(IntoElement)]
struct PoppingIcon {
    key: (String, String),
    icon: AnyElement,
}

impl RenderOnce for PoppingIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let start = cx
            .default_global::<LiveClock>()
            .first_seen((format!("pop:{}", self.key.0), self.key.1));
        let t = motion_clock::since(start).as_secs_f64() / ICON_POP.as_secs_f64();
        if t < 1.0 {
            window.request_animation_frame();
        }
        let scale = 0.3 + 0.7 * CubicBezier::EASE_OUT_CUBIC.ease(t.clamp(0.0, 1.0)) as f32;
        div()
            .flex_none()
            .size(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(16. * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.icon),
            )
    }
}

struct Ctx<'a> {
    c: &'a Chrome<'a>,
    folder: &'a Folder,
    data: &'a FolderData,
    sink: &'a LiveSink,
    colors: LiveColors,
    view: Vec<&'a Tab>,
    hidden_and_items: (HashSet<String>, HashSet<String>),
}

fn send(
    sink: &LiveSink,
    command: LiveCommand,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let sink = Rc::clone(sink);
    move |_, window, cx| sink(command.clone(), window, cx)
}

fn header_action(
    sink: &LiveSink,
    command: LiveCommand,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let dispatch = send(sink, command);
    move |event, window, cx| {
        cx.stop_propagation();
        dispatch(event, window, cx);
    }
}

fn item_icon(x: &Ctx, item: &Item, completion: Option<Completion>) -> AnyElement {
    if let Some(state) = completion {
        let (data, color) = completion_glyph(state, &x.colors);
        return PoppingIcon {
            key: (x.folder.id.clone(), item.id.clone()),
            icon: glyph(data, 14., 16., color, SymbolWeight::Semibold),
        }
        .into_any_element();
    }
    if let Some(pr) = &item.pr {
        return glyph(
            sf("arrow.triangle.pull", Icon::Link),
            12.,
            16.,
            if pr.draft {
                x.colors.draft
            } else {
                x.colors.success
            },
            SymbolWeight::Semibold,
        );
    }
    let profile = &x.c.window.profile_id;
    let favicon = match item.icon.as_deref() {
        Some(url) if url.starts_with("http:") || url.starts_with("https:") => {
            x.c.resolve_favicon(favicon_of(&item.url, Some(url), None, ""), profile)
        }
        own => {
            let url = if item.source == rows::LiveSource::Confluence && own.is_none() {
                rows::LiveSource::Confluence.site()
            } else {
                item.url.as_str()
            };
            x.c.resolve_page_favicon(favicon_of(url, None, own, ""), url, profile)
        }
    };
    render_favicon(&favicon, x.c.look.icon_points(sidebar::ROW_FAVICON), x.c.p)
}

fn trailing(x: &Ctx, item: &Item, completion: Option<Completion>) -> Option<AnyElement> {
    if let Some(state) = completion {
        let (_, color) = completion_glyph(state, &x.colors);
        return Some(
            div()
                .mr(px(space::XS))
                .text_size(px(x.c.points(type_size::caption())))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(state.label())
                .into_any_element(),
        );
    }
    let badge = item.pr.as_ref().and_then(pr_badge)?;
    let (data, color) = badge_look(badge, &x.colors);
    Some(
        div()
            .id(SharedString::from(format!("live-badge:{}", item.id)))
            .flex_none()
            .size(px(SLOT))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(crate::primitives::controls::tooltip(
                badge.tip().into(),
                x.c.p,
            ))
            .child(match data {
                Some(data) => glyph(data, 11., 16., color, SymbolWeight::Semibold),
                None => div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(color)
                    .border(px(0.5))
                    .border_color(x.colors.badge_ring)
                    .into_any_element(),
            })
            .into_any_element(),
    )
}

fn live_item_row(x: &Ctx, item: &Item, in_stack: bool) -> AnyElement {
    let c = x.c;
    let p = *c.p;
    let indent = if in_stack { STACK_INDENT } else { 0.0 };
    let folder = x.folder.id.clone();
    let tab = item_tab(&x.view, &folder, &item.id);
    let active = tab.as_ref().is_some_and(|t| c.is_active(t));
    let away = tab
        .as_ref()
        .and_then(|t| c.state.tab(t.as_str()))
        .is_some_and(|t| crate::sidebar::hover_card::away_from_pin(t));
    let unread = x.data.unread.contains(&item.id);
    let completion = x.data.completing.get(&item.id).copied();
    let fill = row_look::row_fill(c, active, false);
    let title_color = if completion.is_some() {
        p.text_secondary
    } else {
        row_look::title_color(c, active)
    };
    let resettable = away && completion.is_none();
    let control: Option<(Icon, &str, ClickFn)> = match (&tab, &item.pr) {
        (Some(tab), _) => Some((
            Icon::Minus,
            "Close Tab",
            Box::new(c.emit.click(Msg::CloseTab(tab.clone()))),
        )),
        (None, Some(_)) => Some((
            Icon::XMark,
            "Hide Until Refresh",
            Box::new(send(
                x.sink,
                LiveCommand::HideItems {
                    folder: folder.clone(),
                    items: vec![item.id.clone()],
                },
            )),
        )),
        _ => None,
    };
    let hover_key = format!("live-row:{folder}:{}", item.id);
    let open = {
        let sink = Rc::clone(x.sink);
        let folder = folder.clone();
        let id = item.id.clone();
        move |event: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            sink(
                LiveCommand::OpenItem {
                    folder: folder.clone(),
                    item: id.clone(),
                    background: crate::keybindings::primary_held(&event.modifiers()),
                },
                window,
                cx,
            );
        }
    };
    let menu = {
        let sink = Rc::clone(x.sink);
        let folder = folder.clone();
        let id = item.id.clone();
        let tab = tab.clone();
        move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            sink(
                LiveCommand::ItemMenu {
                    folder: folder.clone(),
                    item: id.clone(),
                    tab: tab.clone(),
                    at: event.position,
                },
                window,
                cx,
            );
        }
    };
    let icon_el = if resettable {
        let reset = c.emit.click(Msg::Store(Action::ReturnToPinnedUrl {
            tab: tab.unwrap_or_else(|| TabId::new("")),
        }));
        let reset_button = TabControl::icon(
            SharedString::from(format!("live-reset:{}", item.id)),
            "Back to Pinned URL",
            16.,
        );
        reset_button
            .group("live-reset")
            .on_click(move |e, w, cx| {
                cx.stop_propagation();
                reset(e, w, cx);
            })
            .tooltip(crate::primitives::controls::tooltip(
                "Back to Pinned URL".into(),
                c.p,
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .group_hover("live-reset", |s| s.opacity(0.))
                    .child(item_icon(x, item, completion)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(0.)
                    .group_hover("live-reset", |s| s.opacity(1.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(
                        sf("arrow.uturn.backward", Icon::Undo),
                        11.,
                        16.,
                        title_color,
                        SymbolWeight::Semibold,
                    )),
            )
            .into_any_element()
    } else {
        item_icon(x, item, completion)
    };
    let stacked = in_stack
        .then(|| item.pr.as_ref().and_then(|pr| pr.stack.as_ref()))
        .flatten();
    let slot_rest = trailing(x, item, completion);
    let slot_over = control
        .filter(|_| completion.is_none())
        .map(|(glyph_icon, tip, press)| {
            row_look::close_button(row_id("live-control", &hover_key), glyph_icon, tip, c.p)
                .on_click(move |e, w, cx| {
                    cx.stop_propagation();
                    press(e, w, cx);
                })
                .into_any_element()
        });
    let key = GroupId::new(hover_key.clone());
    let key_for_hover = key.clone();
    let reserve = stacked.is_some() || slot_rest.is_some();
    let item_row = crate::sidebar::tab_row::paint_row(
        crate::sidebar::tab_row::row_frame(row_id("live-row", &hover_key), indent)
            .debug_selector(|| "live-item-row".into())
            .gap(px(sidebar::DIA_ROW_TITLE_GAP)),
        fill,
        if fill.glow {
            row_look::selected_glow(c)
        } else {
            Vec::new()
        },
        completion.is_none(),
        None,
    );
    let row = item_row
        .on_click(open)
        .on_mouse_down(MouseButton::Right, menu)
        .when(unread, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(UNREAD_DOT_LEFT + indent))
                    .top(px((sidebar::row_height() - UNREAD_DOT) / 2.))
                    .child(
                        unread_dot(Some(title_color), p.dark)
                            .debug_selector(|| "live-item-unread".into()),
                    ),
            )
        })
        .child(icon_el)
        .child(
            fade_label(
                if resettable {
                    SharedString::new_static("Back to Pinned URL")
                } else {
                    SharedString::from(item.title.clone())
                },
                title_color,
                row_look::title_size(c),
            )
            .weight(if unread {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            }),
        )
        .when_some(stacked, |this, stack| {
            this.child(
                div().ml(px(space::XS)).child(
                    badge(stack.position.to_string(), c.p)
                        .tone(crate::primitives::controls::BadgeTone::Chip),
                ),
            )
        })
        .when(reserve || slot_over.is_some(), |this| {
            this.child(HoverSwap {
                key,
                rest: slot_rest,
                over: slot_over,
            })
        });
    let hover = {
        let key = key_for_hover;
        let redraw = crate::window::panes::redraw_part();
        move |hovered: &bool, window: &mut Window, cx: &mut App| {
            group_ui(window, cx).set_hovered(&key, Vec::new(), *hovered);
            redraw.run(window, cx);
        }
    };
    if completion.is_some() {
        let held_key = format!("live|{folder}|{}", item.id);
        return CompletingRow {
            key: (folder, item.id.clone()),
            row: row
                .on_hover(crate::sidebar::scroll_hold::held_hover(
                    c.window.id.as_str().to_owned(),
                    held_key,
                    hover,
                ))
                .into_any_element(),
        }
        .into_any_element();
    }
    let stored = c.host.live().and_then(|live| {
        live.items
            .get(&folder)?
            .iter()
            .find(|it| it.id == item.id)
            .cloned()
    });
    match stored {
        Some(stored) => {
            let card_key = TabId::new(format!("live|{folder}|{}", item.id));
            let width = crate::live::card::card_width(&stored);
            let host = std::sync::Arc::clone(c.host);
            let emit = c.emit.clone();
            let window_id = c.window.id.clone();
            crate::sidebar::hover_card::attach_card(row, c, &card_key, width, hover, move || {
                crate::live::card::live_item_card(
                    &crate::live::card::CardContext {
                        host: host.as_ref(),
                        p: &p,
                        emit: &emit,
                        window: &window_id,
                        now: now_millis(),
                    },
                    &folder,
                    &stored,
                )
            })
            .into_any_element()
        }
        None => row.on_hover(hover).into_any_element(),
    }
}

fn section_title(c: &Chrome, title: &str) -> AnyElement {
    div()
        .flex_none()
        .h(px(SECTION_HEIGHT))
        .px(px(sidebar::ROW_CONTENT_LEFT))
        .pt(px(SECTION_HEIGHT - space::XXS - CAPTION_LINE))
        .pb(px(space::XXS))
        .text_size(px(c.points(type_size::caption())))
        .line_height(px(CAPTION_LINE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.p.text_secondary)
        .truncate()
        .child(SharedString::from(title.to_owned()))
        .into_any_element()
}

fn list_row(
    c: &Chrome,
    id: String,
    height: f32,
    trailing: f32,
    clickable: bool,
) -> gpui::Stateful<gpui::Div> {
    crate::sidebar::tab_row::paint_row(
        TabControl::content_inset(
            TabControl::frame(SharedString::from(id), height, row_look::chrome_radius()),
            sidebar::ROW_CONTENT_LEFT,
            trailing,
        )
        .flex_none(),
        row_look::row_fill(c, false, false),
        Vec::new(),
        clickable,
        None,
    )
}

fn note_row(x: &Ctx, note: &Note) -> AnyElement {
    let c = x.c;
    let p = *c.p;
    let folder = x.folder.id.clone();
    let press = match note {
        Note::Error(_) => Some(LiveCommand::FixError { folder }),
        Note::Hidden(_) => Some(LiveCommand::Refresh { folder }),
        _ => None,
    };
    list_row(
        c,
        format!("live-note:{}", x.folder.id),
        NOTE_HEIGHT,
        sidebar::ROW_TRAILING,
        press.is_some(),
    )
    .gap(px(space::S))
    .when_some(press, |this, press| this.on_click(send(x.sink, press)))
    .map(|this| match note {
        Note::Loading => this.child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(refresh_spinner(
                    sf("arrow.triangle.2.circlepath", Icon::Sync),
                    SymbolWeight::Regular,
                    p.text_secondary,
                )),
        ),
        Note::Error(_) => this.child(glyph(
            sf("exclamationmark.triangle.fill", Icon::WarningFill),
            10.,
            16.,
            x.colors.pending,
            SymbolWeight::Regular,
        )),
        _ => this,
    })
    .child(
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(c.points(type_size::small())))
            .text_color(p.text_secondary)
            .line_clamp(2)
            .child(note.text()),
    )
    .into_any_element()
}

fn more_row(x: &Ctx, section: rows::Section, count: usize) -> AnyElement {
    let c = x.c;
    list_row(
        c,
        format!("live-more:{}:{}", x.folder.id, section.key()),
        MORE_HEIGHT,
        0.0,
        true,
    )
    .on_click(send(
        x.sink,
        LiveCommand::ShowAll {
            folder: x.folder.id.clone(),
            section,
        },
    ))
    .child(glyph(
        sf("ellipsis", Icon::Ellipsis),
        11.,
        16.,
        c.p.text_secondary,
        SymbolWeight::Regular,
    ))
    .child(
        div()
            .ml(px(TEXT_GAP))
            .text_size(px(c.points(type_size::small())))
            .text_color(c.p.text_secondary)
            .child(format!("Show {count} More")),
    )
    .into_any_element()
}

fn stack_action_radius() -> f32 {
    row_look::action_radius(row_look::chrome_radius(), STACK_HEIGHT)
}

fn stack_block(x: &Ctx, id: &str, repo: &str, items: &[Item]) -> (AnyElement, f32) {
    let c = x.c;
    let p = *c.p;
    let collapsed = x.data.collapsed_stacks.contains(id);
    let tab_open = stack_tab_open(&x.view, &x.folder.id, items);
    let short = repo.split('/').nth(1).unwrap_or(repo).to_owned();
    let key = GroupId::new(format!("stack:{}:{id}", x.folder.id));
    let hide = (!tab_open).then(|| {
        row_look::close_button_with_radius(
            row_id("live-stack-hide", key.as_str()),
            Icon::XMark,
            "Hide Stack Until Refresh",
            c.p,
            stack_action_radius(),
        )
        .on_click({
            let sink = Rc::clone(x.sink);
            let folder = x.folder.id.clone();
            let stack = id.to_owned();
            move |_, w, cx| {
                cx.stop_propagation();
                sink(
                    LiveCommand::HideStack {
                        folder: folder.clone(),
                        stack: stack.clone(),
                    },
                    w,
                    cx,
                );
            }
        })
        .into_any_element()
    });
    let header = list_row(
        c,
        format!("live-stack:{}", key.as_str()),
        STACK_HEIGHT,
        space::M,
        true,
    )
    .a11y_button(if collapsed {
        "Expand pull request stack"
    } else {
        "Collapse pull request stack"
    })
    .aria_expanded(!collapsed)
    .on_click(send(
        x.sink,
        LiveCommand::ToggleStack {
            stack: id.to_owned(),
        },
    ))
    .on_hover({
        let key = key.clone();
        let redraw = crate::window::panes::redraw_part();
        crate::sidebar::scroll_hold::held_hover(
            x.c.window.id.as_str().to_owned(),
            format!("live-stack:{}", key.as_str()),
            move |hovered, window, cx| {
                group_ui(window, cx).set_hovered(&key, Vec::new(), *hovered);
                redraw.run(window, cx);
            },
        )
    })
    .child(glyph(
        sf("square.stack.3d.up", Icon::Tabs),
        11.,
        16.,
        p.text_secondary,
        SymbolWeight::Regular,
    ))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .ml(px(TEXT_GAP))
            .text_size(px(c.points(type_size::small())))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_secondary)
            .truncate()
            .child(format!("{short} stack")),
    )
    .child(div().mr(px(space::XS)).child(HoverSwap {
        key: key.clone(),
        rest: Some(badge(items.len().to_string(), c.p).into_any_element()),
        over: hide,
    }))
    .child(StackChevron {
        key: key.clone(),
        open: !collapsed,
        color: p.text_secondary,
    })
    .into_any_element();
    let members: Vec<FoldMember> = items
        .iter()
        .map(|item| FoldMember {
            element: live_item_row(x, item, true),
            height: sidebar::row_height(),
            kept: false,
        })
        .collect();
    let open_height = sidebar::row_gap()
        + items.len() as f32 * sidebar::row_height()
        + items.len().saturating_sub(1) as f32 * sidebar::row_gap();
    let height = STACK_HEIGHT + if collapsed { 0.0 } else { open_height };
    (
        GroupBlock {
            window_key: x.c.window.id.as_str().to_owned(),
            id: GroupId::new(format!("fold:{}", key.as_str())),
            ancestors: Vec::new(),
            collapsed,
            fill: Hsla::transparent_black(),
            stroke: Hsla::transparent_black(),
            at_rest: false,
            active_indicator: None,
            header: div()
                .mt(px(-STACK_LIFT))
                .when(collapsed, |this| this.mb(px(STACK_LIFT)))
                .child(header)
                .into_any_element(),
            members,
            flat: None,
            first_gap: [
                sidebar::row_gap() + STACK_LIFT,
                sidebar::row_gap() + STACK_LIFT,
            ],
            fold_sides: (0.0, 0.0),
            pad_bottom: Some(0.0),
            pad_y: 0.0,
        }
        .into_any_element(),
        height,
    )
}

#[derive(IntoElement)]
struct StackChevron {
    key: GroupId,
    open: bool,
    color: Hsla,
}

impl RenderOnce for StackChevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fold = GroupId::new(format!("fold:{}", self.key.as_str()));
        let (open, _) = group_ui(window, cx).open(&fold, self.open);
        div()
            .flex_none()
            .size(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::sidebar::group_list::glyphs::turned(
                crate::sidebar::group_list::glyphs::CHEVRON_DOWN,
                12.,
                self.color,
                gpui::turns(-0.25 * (1.0 - open)),
            ))
    }
}

fn header(x: &Ctx) -> AnyElement {
    let c = x.c;
    let p = *c.p;
    let folder = x.folder;
    let collapsed = folder.collapsed;
    let title_color = group_title_color(c.look.dark, c.look.high_contrast);
    let status = x.data.status.as_ref();
    let busy = updating(status);
    let tip = status_text(status, x.data.hidden.len(), now_millis());
    let refresh = LiveCommand::Refresh {
        folder: folder.id.clone(),
    };
    let key = GroupId::new(format!("live-header:{}", folder.id));
    let error = status.and_then(|s| s.error);
    let slot: AnyElement = if busy {
        TabControl::icon(
            SharedString::from(format!("live-spinner:{}", folder.id)),
            "Refresh folder",
            SLOT,
        )
        .debug_selector(|| "live-folder-spinner".into())
        .tooltip(crate::primitives::controls::tooltip(tip.into(), c.p))
        .on_click(header_action(x.sink, refresh))
        .child(refresh_arrow_spinner(p.text_secondary))
        .into_any_element()
    } else {
        let rest = (collapsed || error.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .mr(px(space::XXS))
                .gap(px(space::XS))
                .when(collapsed && !x.data.unread.is_empty(), |this| {
                    this.child(
                        unread_dot(Some(title_color), p.dark)
                            .debug_selector(|| "live-folder-unread".into()),
                    )
                })
                .when(collapsed, |this| {
                    this.child(badge(x.data.items.len().to_string(), c.p))
                })
                .when_some(error, |this, (kind, source)| {
                    this.child(
                        TabControl::icon(
                            SharedString::from(format!("live-warning:{}", folder.id)),
                            rows::error_text(kind, source),
                            18.,
                        )
                        .aria_description("Resolves the warning")
                        .on_click(header_action(
                            x.sink,
                            LiveCommand::FixError {
                                folder: folder.id.clone(),
                            },
                        ))
                        .child(glyph(
                            sf("exclamationmark.triangle.fill", Icon::WarningFill),
                            10.,
                            18.,
                            x.colors.pending,
                            SymbolWeight::Regular,
                        )),
                    )
                })
                .into_any_element()
        });
        let over = IconButton::new(row_id("live-refresh", &folder.id), Icon::Reload, c.p)
            .glyph(icon_button::S.glyph)
            .square(SLOT, row_look::group_action_radius())
            .tooltip(tip, c.p)
            .on_click(header_action(x.sink, refresh))
            .into_any_element();
        HoverSwap {
            key: key.clone(),
            rest,
            over: Some(over),
        }
        .into_any_element()
    };
    let menu = {
        let sink = Rc::clone(x.sink);
        let folder = folder.id.clone();
        move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            sink(
                LiveCommand::FolderMenu {
                    folder: folder.clone(),
                    at: event.position,
                },
                window,
                cx,
            );
        }
    };
    let header = TabControl::content_inset(
        TabControl::action(
            row_id("live-header", &folder.id),
            folder.name.clone(),
            sidebar::row_height(),
            sidebar::group_inner_radius(),
        ),
        sidebar::ROW_CONTENT_LEFT,
        row_look::close_inset(),
    );
    header
        .aria_expanded(!collapsed)
        .debug_selector(|| "live-folder-header".into())
        .relative()
        .flex_none()
        .on_hover({
            let redraw = crate::window::panes::redraw_part();
            crate::sidebar::scroll_hold::held_hover(
                x.c.window.id.as_str().to_owned(),
                format!("live-header:{}", folder.id),
                move |hovered, window, cx| {
                    group_ui(window, cx).set_hovered(&key, Vec::new(), *hovered);
                    redraw.run(window, cx);
                },
            )
        })
        .on_click(send(
            x.sink,
            LiveCommand::ToggleFolder {
                folder: folder.id.clone(),
                collapsed: !collapsed,
            },
        ))
        .on_mouse_down(MouseButton::Right, menu)
        .child(live_folder_icon(c, folder, !collapsed))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(c.points(line_height::PROSE_BODY)))
                .ml(px(TITLE_GAP))
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .flex()
                        .pr(px(TITLE_TRAILING))
                        .child(
                            fade_label(
                                SharedString::from(folder.name.clone()),
                                title_color,
                                c.points(type_size::body()),
                            )
                            .weight(FontWeight::MEDIUM)
                            .line_height(c.points(line_height::PROSE_BODY))
                            .hug(),
                        ),
                ),
        )
        .child(
            div()
                .flex_none()
                .debug_selector(|| "live-folder-controls".into())
                .self_stretch()
                .flex()
                .items_center()
                .child(slot),
        )
        .into_any_element()
}

pub fn live_folder_block(
    c: &Chrome,
    folder: &Folder,
    data: &FolderData,
    sink: &LiveSink,
) -> AnyElement {
    let window = c.window.id.as_str();
    let view: Vec<&Tab> = c
        .state
        .view_tabs(window, None)
        .into_iter()
        .map(|t| t.as_ref())
        .collect();
    let item_ids: HashSet<String> = data.items.iter().map(|i| i.id.clone()).collect();
    let x = Ctx {
        c,
        folder,
        data,
        sink,
        colors: live_colors(c),
        view,
        hidden_and_items: (data.hidden.clone(), item_ids),
    };
    let (hidden, items) = &x.hidden_and_items;
    let show_all: HashSet<Section> = data
        .show_all
        .iter()
        .filter(|(shown_in, _)| shown_in == window)
        .map(|(_, section)| *section)
        .collect();
    let rows = folder_rows(folder, &data.items, &show_all);
    let stray_ids = strays(&x.view, &folder.id, items, hidden);
    let active = active_live_tab(c.active.map(|t| t.as_ref()), &folder.id, hidden);
    let keep = folder
        .collapsed
        .then(|| keep_key(&rows, &stray_ids, active.as_ref()))
        .flatten();
    let mut members: Vec<FoldMember> = Vec::new();
    let mut push = |key: String, element: AnyElement, height: f32| {
        let kept = keep.as_deref() == Some(key.as_str());
        members.push(FoldMember {
            element,
            height,
            kept,
        });
    };
    if rows.is_empty() {
        push(
            "note".into(),
            note_row(&x, &folder_note(folder, data)),
            NOTE_HEIGHT,
        );
    }
    for row in &rows {
        let key = row.key();
        match row {
            Row::Header { title, .. } => push(key, section_title(c, title), SECTION_HEIGHT),
            Row::More { section, count } => push(key, more_row(&x, *section, *count), MORE_HEIGHT),
            Row::Item(item) => push(key, live_item_row(&x, item, false), sidebar::row_height()),
            Row::Stack { id, repo, items } => {
                let (element, height) = stack_block(&x, id, repo, items);
                push(key, element, height);
            }
        }
    }
    for id in &stray_ids {
        if let Some(tab) = c.state.tab(id.as_str()) {
            push(
                format!("stray:{id}"),
                tab_row(c, tab, 0),
                sidebar::row_height(),
            );
        }
    }
    let open_item: crate::sidebar::completed_footer::OpenItem = {
        let sink = Rc::clone(sink);
        let folder_id = folder.id.clone();
        Rc::new(move |item: &str, window: &mut Window, cx: &mut App| {
            sink(
                LiveCommand::OpenItem {
                    folder: folder_id.clone(),
                    item: item.to_owned(),
                    background: false,
                },
                window,
                cx,
            )
        })
    };
    if let Some(footer) = crate::sidebar::completed_footer::footer(
        c,
        &folder.id,
        &crate::sidebar::completed_footer::shown_rows(&data.completed, &[], now_millis()),
        open_item,
    ) {
        push("completed".into(), footer, COMPLETED_HEIGHT);
    }
    let (fill, stroke, at_rest) = group_surface(folder.color, (c.p.group_box, c.p.group_stroke));
    GroupBlock {
        window_key: c.window.id.as_str().to_owned(),
        id: GroupId::new(format!("livefolder|{}", folder.id)),
        ancestors: Vec::new(),
        collapsed: folder.collapsed,
        fill,
        stroke,
        at_rest,
        active_indicator: None,
        header: header(&x),
        members,
        flat: None,
        first_gap: [0.0, 0.0],
        fold_sides: (BOX_PAD, BOX_PAD),
        pad_bottom: Some(PAD),
        pad_y: sidebar::GROUP_BORDER,
    }
    .into_any_element()
}

#[derive(Debug, Default)]
pub struct LiveFeed {
    pub(crate) source: std::sync::Weak<ardia_state::live::LiveState>,
    pub folders: Vec<(Folder, FolderData)>,
}

impl PartialEq for LiveFeed {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

fn folders<'a>(c: &Chrome<'a>) -> &'a [(Folder, FolderData)] {
    c.ui.live_feed.as_ref().map_or(&[], |feed| &feed.folders)
}

pub fn has_folders(c: &Chrome, profile: &ardia_state::ProfileId) -> bool {
    folders(c).iter().any(|(f, _)| &f.profile_id == profile)
}

pub fn pinned_list(
    c: &Chrome,
    profile: &ardia_state::ProfileId,
    pinned: &[crate::sidebar::model::Entry],
    (key, handle): (&str, &gpui::ScrollHandle),
    viewport_hint: f32,
) -> Option<(AnyElement, bool)> {
    let folders = folders(c);
    let entries: Vec<(String, usize)> = pinned
        .iter()
        .enumerate()
        .map(|(i, e)| (entry_anchor(e, c.state), i))
        .collect();
    let shown: Vec<(Folder, usize)> = folders
        .iter()
        .enumerate()
        .filter(|(_, (f, _))| &f.profile_id == profile)
        .map(|(i, (f, _))| (f.clone(), usize::MAX - i))
        .collect();
    let folded = (!pinned.is_empty() || !shown.is_empty())
        && crate::sidebar::clear_divider::pinned_collapsed(c, profile);
    let kept = if folded {
        let active = c.active.map(|tab| &tab.id);
        let live = c.active.and_then(|tab| {
            let item = tab.live_item.as_ref()?;
            shown
                .iter()
                .find(|(folder, _)| folder.id == item.folder_id)
                .map(|(_, slot)| (*slot, &tab.id))
        });
        live.or_else(|| {
            pinned
                .iter()
                .enumerate()
                .filter_map(|(slot, entry)| Some((slot, entry.most_recent_tab(active)?)))
                .max_by_key(|(_, tab)| (Some(&tab.id) == active, tab.last_active_at))
                .filter(|(_, tab)| {
                    Some(&tab.id) == active || !ardia_state::closed::is_closed_pin(c.state, &tab.id)
                })
                .map(|(slot, tab)| (slot, &tab.id))
        })
    } else {
        None
    };
    let kept_id = kept.map(|(_, id)| id);
    let (placed, tail_from) = place_live(entries, &shown);
    let trailing: HashSet<usize> = placed[tail_from..].iter().copied().collect();
    let slots: Vec<usize> = placed
        .into_iter()
        .filter(|slot| *slot < pinned.len() || folders.get(usize::MAX - slot).is_some())
        .filter(|slot| !folded || kept.is_some_and(|(index, _)| index == *slot))
        .collect();
    if slots.is_empty() {
        return None;
    }
    let pinned_end_at = slots.iter().position(|slot| trailing.contains(slot));
    let sink = crate::live::feed::sink_for(&c.window.id, c.emit, c.host);
    let window = c.window.id.as_str();
    let everything = crate::sidebar::drag::needs_every_row(window);
    let mut moving = crate::sidebar::motion_rows(c);
    let items: Vec<crate::primitives::virtual_list::VirtualItem> = slots
        .iter()
        .map(|&slot| {
            if slot < pinned.len() {
                crate::primitives::virtual_list::VirtualItem::new(
                    crate::sidebar::entry_key(&pinned[slot]),
                    crate::sidebar::model::with_folded_pin_kept(kept_id, || {
                        crate::sidebar::model::entry_height(c.state, window, &pinned[slot])
                    }),
                )
            } else {
                let folder = &folders[usize::MAX - slot].0;
                crate::primitives::virtual_list::VirtualItem::new(
                    SharedString::from(format!("live:{}", folder.id)),
                    ardia_theme::layout::sidebar::row_height(),
                )
            }
        })
        .collect();
    let room_holder = pinned_end_at
        .filter(|_| crate::sidebar::drag_motion::pinned_end_room(window).is_some())
        .map(|ix| items[ix].key.clone());
    let list = Some(
        crate::primitives::virtual_list::virtual_list(
            SharedString::from(format!("sidebar-pinned:{key}")),
            handle,
        )
        .items(items)
        .gap(ardia_theme::layout::sidebar::row_gap())
        .keep(crate::sidebar::active_entry_key(c))
        .keep(std::mem::take(&mut moving.keys))
        .keep(room_holder)
        .viewport_hint(viewport_hint)
        .render_all(everything)
        .scope(SharedString::from(window.to_owned()))
        .render(|ix, _| {
            let slot = slots[ix];
            if slot < pinned.len() {
                crate::sidebar::model::with_folded_pin_kept(kept_id, || {
                    crate::sidebar::group_list::entry(c, &pinned[slot], &moving)
                })
            } else {
                let (folder, data) = &folders[usize::MAX - slot];
                let block = live_folder_block(&c.ink(), folder, data, &sink);
                if pinned_end_at == Some(ix) {
                    div()
                        .flex()
                        .flex_col()
                        .child(crate::sidebar::drag::pinned_tail(c))
                        .child(block)
                        .into_any_element()
                } else {
                    block
                }
            }
        }),
    );
    list.map(|list| (list, pinned_end_at.is_some()))
}

#[cfg(test)]
mod ui_tests {
    use super::rows::fixtures::{folder, pr};
    use super::rows::{FetchState, FolderKind, PrBadge, Section, Status};
    use super::*;
    use crate::tests::support::Browser;
    use gpui::TestAppContext;

    fn live_pass(clock: &mut LiveClock, batch: usize, rows: usize) -> Vec<Instant> {
        (0..rows)
            .map(|i| clock.first_seen((format!("folder-{batch}"), format!("item-{i}"))))
            .collect()
    }

    #[test]
    fn stack_actions_use_the_fixed_stack_height_at_every_tab_size() {
        for minimal in [false, true] {
            row_look::sync_chrome_radius(None, minimal);
            for size in ardia_theme::SidebarTextSize::all() {
                sidebar::set_row_metrics(sidebar::RowMetrics::of(minimal, size));
                assert_eq!(
                    stack_action_radius(),
                    icon_button::nested_radius(
                        row_look::chrome_radius(),
                        (STACK_HEIGHT - SLOT) / 2.0,
                        SLOT,
                    ),
                    "{minimal} {size:?}",
                );
            }
        }
        sidebar::set_row_metrics(sidebar::RowMetrics::BASE);
        row_look::sync_chrome_radius(None, false);
    }

    #[test]
    fn every_live_row_drawn_in_one_pass_keeps_its_start_past_the_cap() {
        motion_clock::step_by_hand();
        let mut clock = LiveClock::default();
        let rows = LIVE_STARTS_KEPT + LIVE_STARTS_KEPT / 4;
        let first = live_pass(&mut clock, 0, rows);
        motion_clock::advance(Duration::from_millis(16));
        assert_eq!(live_pass(&mut clock, 0, rows), first);
    }

    #[test]
    fn starts_of_rows_that_finished_completing_are_forgotten() {
        motion_clock::step_by_hand();
        let mut clock = LiveClock::default();
        let rows = LIVE_STARTS_KEPT * 3 / 4;
        let mut most = 0;
        for batch in 0..8 {
            live_pass(&mut clock, batch, rows);
            most = most.max(clock.first_seen.len());
            motion_clock::advance(rows::COMPLETION_WINDOW + Duration::from_millis(1));
        }
        assert_eq!(clock.first_seen.len(), rows);
        assert!(most <= 2 * LIVE_STARTS_KEPT, "{most}");
    }

    #[test]
    fn badge_and_completion_colours_follow_the_live_tokens() {
        let colors = LiveColors {
            pending: Hsla::red(),
            merged: Hsla::blue(),
            draft: Hsla::black(),
            conflict: Hsla::green(),
            ci_track: Hsla::white(),
            badge_ring: Hsla::white(),
            avatar_fill: Hsla::white(),
            success: Hsla::white(),
            failure: Hsla::red(),
        };
        assert_eq!(badge_look(PrBadge::Pending, &colors), (None, Hsla::red()));
        assert_eq!(badge_look(PrBadge::Conflict, &colors).1, Hsla::green());
        assert_eq!(
            completion_glyph(Completion::Merged, &colors).1,
            Hsla::blue()
        );
        assert_eq!(
            completion_glyph(Completion::Closed, &colors).0.symbol,
            "xmark.circle.fill"
        );
    }

    #[gpui::test]
    fn a_narrow_live_folder_title_stops_before_the_unread_dot_and_count(cx: &mut TestAppContext) {
        use crate::primitives::fade_label::take_painted_labels;
        use ardia_state::settings::SettingsPatch;

        let mut f = folder(FolderKind::PullRequests);
        f.name = "Pull Requests".into();
        f.collapsed = true;
        let data = FolderData {
            items: vec![pr("1", Section::Review, None)],
            unread: HashSet::from(["1".into()]),
            ..Default::default()
        };
        let browser = Browser::open_with(cx, |host| host.set_live_folder(f, data));
        browser.patch(
            cx,
            SettingsPatch::new().set("sidebarWidth", ardia_theme::layout::SIDEBAR_MIN_WIDTH),
        );
        let _ = take_painted_labels();
        browser.redraw(cx);
        let header = browser.drawn(cx, "live-folder-header");
        let controls = browser.drawn(cx, "live-folder-controls");
        let unread = browser.drawn(cx, "live-folder-unread");
        assert_eq!(unread.size.width, px(UNREAD_DOT));
        assert!(controls.contains(&unread.center()));
        let (title, _) = take_painted_labels()
            .into_iter()
            .find(|(bounds, _)| header.contains(&bounds.center()))
            .expect("live folder title");
        assert!(title.size.width > px(0.));
        assert!(title.right() + px(TITLE_TRAILING) <= controls.left());
    }

    #[gpui::test]
    fn refreshing_a_busy_folder_does_not_toggle_its_header(cx: &mut TestAppContext) {
        use crate::mock::HostCall;
        use ardia_state::live::LiveCommand as Command;
        let mut f = folder(FolderKind::PullRequests);
        f.after = Some(None);
        let data = FolderData {
            status: Some(Status {
                state: FetchState::Updating,
                last_fetch: Some(0),
                error: None,
            }),
            ..Default::default()
        };
        let browser = Browser::open_with(cx, |host| host.set_live_folder(f, data));
        browser.redraw(cx);
        browser.host.take_calls();
        browser.click(cx, "live-folder-spinner");
        let calls = browser.host.calls();
        assert!(calls.contains(&HostCall::Live(Command::Refresh {
            folder: "lf".into(),
            manual: true
        })));
        assert!(
            !calls
                .iter()
                .any(|call| matches!(call, HostCall::Live(Command::SetCollapsed { .. })))
        );
    }

    #[gpui::test]
    fn a_live_folder_renders_rows_and_sends_its_clicks(cx: &mut TestAppContext) {
        let mut f = folder(FolderKind::PullRequests);
        f.after = Some(None);
        let data = FolderData {
            items: vec![
                pr("1", Section::Authored, None),
                pr("2", Section::Review, None),
            ],
            unread: HashSet::from(["1".into()]),
            status: Some(Status {
                state: FetchState::Idle,
                last_fetch: Some(0),
                error: None,
            }),
            ..FolderData::default()
        };
        let browser = Browser::open_with(cx, |host| host.set_live_folder(f, data));
        browser.redraw(cx);
        assert!(browser.bounds(cx, "live-folder-header").is_some());
        let unread = browser.drawn(cx, "live-item-unread");
        assert_eq!(unread.size.height, px(UNREAD_DOT));
        assert!(browser.bounds(cx, "live-folder-unread").is_none());
        browser.host.take_calls();
        browser.click(cx, "live-folder-header");
        assert!(browser.host.calls().contains(&crate::mock::HostCall::Live(
            ardia_state::live::LiveCommand::SetCollapsed {
                folder: "lf".into(),
                collapsed: true
            }
        )));
    }

    #[gpui::test]
    fn rows_below_a_live_folder_follow_each_fold_frame(cx: &mut TestAppContext) {
        use crate::sidebar::group_list::motion::{FOLD, FOLD_CURVE};
        use crate::tests::support::SteppedClock;
        use gpui::AppContext as _;

        let _clock = SteppedClock::start();
        let mut folder = folder(FolderKind::PullRequests);
        folder.after = Some(None);
        folder.collapsed = true;
        let data = FolderData {
            items: vec![pr("1", Section::Authored, None)],
            ..FolderData::default()
        };
        let browser = Browser::open_with(cx, |host| {
            host.set_live_folder(folder.clone(), data.clone());
        });
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(browser.handle.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
                window.debug_bounds("clear-divider").unwrap().top()
                    - window.debug_bounds("live-folder-header").unwrap().bottom()
            })
            .unwrap()
        };
        let closed = draw(cx);
        folder.collapsed = false;
        browser.host.set_live_folder(folder.clone(), data.clone());
        cx.run_until_parked();
        draw(cx);
        motion_clock::advance(FOLD / 4);
        let opening = draw(cx);
        motion_clock::advance(FOLD);
        draw(cx);
        let open = draw(cx);
        assert!(open > closed);

        folder.collapsed = true;
        browser.host.set_live_folder(folder, data);
        cx.run_until_parked();
        draw(cx);
        motion_clock::advance(FOLD / 4);
        let closing = draw(cx);
        motion_clock::advance(FOLD);
        let settled = draw(cx);

        let share = FOLD_CURVE.ease(0.25) as f32;
        let travel = open - closed;
        let expected_opening = closed + travel * share;
        let expected_closing = open - travel * share;
        assert!(
            (opening - expected_opening).abs() <= px(1.0),
            "divider during opening: {opening:?}, expected {expected_opening:?}"
        );
        assert!(
            (closing - expected_closing).abs() <= px(1.0),
            "divider during closing: {closing:?}, expected {expected_closing:?}"
        );
        assert_eq!(settled, closed);
    }

    #[gpui::test]
    fn two_windows_share_one_live_feed_and_each_click_acts_in_its_own_window(
        cx: &mut TestAppContext,
    ) {
        use ardia_state::live::{LiveFolderKind, LiveItem, LiveSourceId, LiveState};
        use std::collections::{HashMap, HashSet};
        let first = Browser::open(cx);
        let profile = first
            .state()
            .window(first.window.as_str())
            .expect("window")
            .profile_id
            .clone();
        let mut live = LiveState::default();
        let folder = live.create_folder(
            "lf".into(),
            profile.as_str(),
            LiveFolderKind::PullRequests,
            None,
            0,
        );
        live.apply_fetch(
            &folder,
            vec![LiveItem {
                id: "a".into(),
                source: LiveSourceId::Github,
                url: "https://github.com/o/r/pull/1".into(),
                title: "A".into(),
                subtitle: String::new(),
                icon: None,
                updated_at: 0,
                section: Some(ardia_state::live::PullRequestSection::Review),
                pr: None,
                doc: None,
            }],
            &HashMap::new(),
            1,
            &HashSet::new(),
            &HashSet::new(),
        );
        first.host.set_live(live);
        let second_id = first
            .host
            .open_window(
                ardia_state::windows::WindowKind::Main,
                Some("https://example.com/b"),
            )
            .expect("a second window");
        let shared: std::sync::Arc<dyn crate::UiHost> = first.host.clone();
        let second = cx
            .update(|cx| {
                crate::open_browser_window(
                    shared,
                    crate::OpenWindowTarget {
                        window_id: second_id.clone(),
                        ..crate::OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("the second window opens")
            .downcast::<crate::window::browser_window::BrowserWindowView>()
            .expect("a browser window");
        cx.run_until_parked();
        first.redraw(cx);
        let feed = first.view(cx, |view| {
            view.ui().live_feed.clone().expect("the first feed")
        });
        for _ in 0..3 {
            first.redraw(cx);
            second
                .update(cx, |_, window, _| window.refresh())
                .expect("the second window");
            cx.run_until_parked();
        }
        let other = second
            .read_with(cx, |view, _| {
                view.ui().live_feed.clone().expect("the second feed")
            })
            .expect("the second window");
        assert!(std::sync::Arc::ptr_eq(&feed, &other));
        first.host.take_calls();
        first.click(cx, "live-item-row");
        let opened: Vec<_> = first
            .host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                crate::mock::HostCall::Live(ardia_state::live::LiveCommand::OpenItem {
                    window,
                    ..
                }) => Some(window),
                _ => None,
            })
            .collect();
        assert_eq!(
            opened,
            vec![first.window.clone()],
            "a click in the first window opens the item in the first window"
        );
    }

    #[gpui::test]
    fn hovering_completed_pushes_pinned_rows_below_instead_of_overlapping(cx: &mut TestAppContext) {
        use crate::sidebar::completed_footer::{CompletedRow, HEADER_HEIGHT, ROW_HEIGHT};
        use crate::tests::support::SteppedClock;
        use ardia_state::{Action, model::TabPin};
        use gpui::Modifiers;

        let _clock = SteppedClock::start();
        let now = now_millis();
        let mut f = folder(FolderKind::PullRequests);
        f.after = Some(None);
        let data = FolderData {
            items: (1..=6)
                .map(|i| pr(&i.to_string(), Section::Authored, None))
                .collect(),
            completed: (1..=6)
                .map(|i| CompletedRow {
                    item: format!("done-{i}"),
                    title: format!("done PR {i}"),
                    state: Completion::Merged,
                    at: now - 1_000,
                })
                .collect(),
            status: Some(Status {
                state: FetchState::Idle,
                last_fetch: Some(now),
                error: None,
            }),
            ..FolderData::default()
        };
        let browser = Browser::open_with(cx, |host| host.set_live_folder(f, data));
        let pinned_tab = browser.new_tab(cx, "https://hackathons.test/");
        browser.set_pin(cx, &pinned_tab, Some(TabPin::Row));
        browser.act(
            cx,
            Action::CreateGroup {
                tabs: vec![pinned_tab],
                name: "hackathons".into(),
            },
        );
        browser.redraw(cx);
        browser.redraw(cx);

        let footer_before = browser.drawn(cx, "completed-footer");
        let group_before = browser.drawn(cx, "group-header");
        assert!(
            footer_before.bottom() <= group_before.top(),
            "initially clear: footer={footer_before:?} group={group_before:?}"
        );

        let mut visual = browser.visual(cx);
        for _ in 0..30 {
            motion_clock::advance(Duration::from_millis(16));
            visual.update(|window, cx| window.simulate_next_frame(cx));
            visual.run_until_parked();
        }
        visual.simulate_mouse_move(footer_before.center(), None, Modifiers::none());
        visual.run_until_parked();
        for frame in 0..20 {
            motion_clock::advance(Duration::from_millis(16));
            visual.update(|window, cx| window.simulate_next_frame(cx));
            visual.run_until_parked();
            let footer_now = visual
                .debug_bounds("completed-footer")
                .expect("completed-footer bounds");
            let group_now = visual
                .debug_bounds("group-header")
                .expect("group-header bounds");
            assert!(
                footer_now.bottom() <= group_now.top(),
                "frame {frame}: completed footer overlapped the group below: footer={footer_now:?} group={group_now:?}"
            );
        }

        let footer_after = visual
            .debug_bounds("completed-footer")
            .expect("completed-footer bounds");
        let group_after = visual
            .debug_bounds("group-header")
            .expect("group-header bounds");
        assert!(
            footer_after.size.height > px(HEADER_HEIGHT + 3.0 * ROW_HEIGHT),
            "completed footer should have expanded: before={footer_before:?} after={footer_after:?}"
        );
        assert!(
            group_after.top() > group_before.top() + px(3.0 * ROW_HEIGHT),
            "group below should be pushed down when completed expands: before={group_before:?} after={group_after:?}"
        );

        visual.simulate_mouse_move(gpui::point(px(0.0), px(0.0)), None, Modifiers::none());
        visual.run_until_parked();
        for _ in 0..30 {
            motion_clock::advance(Duration::from_millis(25));
            visual.update(|window, cx| window.simulate_next_frame(cx));
            visual.run_until_parked();
        }
        let group_restored = visual
            .debug_bounds("group-header")
            .expect("group-header bounds");
        assert!(
            (f32::from(group_restored.top() - group_before.top())).abs() < 4.0,
            "group below should pull back up after completed closes: before={group_before:?} restored={group_restored:?}"
        );
    }
}
