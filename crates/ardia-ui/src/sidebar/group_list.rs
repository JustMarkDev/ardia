pub(crate) mod folder_art;
pub(crate) mod glyphs;
pub(crate) mod motion;
pub(crate) mod panel;

use std::sync::Arc;

use crate::primitives::a11y::Accessible;
use crate::scale::{px, snap_to_device};
use crate::sidebar::motion_clock;
use ardia_state::group_names::{Member, group_label};
use ardia_state::groups::{self, GroupColor, TabGroup};
use ardia_state::{Action, GroupId, GroupPatch, TabId};
use ardia_theme::RgbaColor;
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, App, FontWeight, Hsla, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, prelude::*,
};

pub use folder_art::{FolderPalette, folder_art, folder_palette, group_tint};

use crate::msg::{MenuTarget, Msg, RenameTarget};
use crate::primitives::controls::IconButton;
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::hsla;
use crate::sidebar::list_motion;
use crate::sidebar::model::{
    Entry, entry_height, head_gap, kept_children, members_pad_bottom, shows_extra_tabs,
};
use crate::sidebar::tab_row::{row_id, split_row, tab_row};
use crate::window::chrome::{Chrome, TabDrag};
use motion::group_ui;

pub const GROUP_HEADER: &str = "group-header";
pub const GROUP_INNER_RADIUS: f32 = sidebar::GROUP_RADIUS - sidebar::GROUP_BORDER;
pub const TITLE_GAP: f32 = sidebar::DIA_ROW_TITLE_GAP;
pub const TITLE_TRAILING: f32 = 8.0;
pub const TITLE_BOX_GAP: f32 = sidebar::ROW_TITLE_GAP;
pub const HOVER_SLOT: f32 = 22.0;
pub const CHEVRON_BOX: f32 = 10.0;
pub const SHARED_MARK_GAP: f32 = 4.0;
const MEMBER_SIDES: (f32, f32) = (sidebar::GROUP_INDENT, sidebar::GROUP_INSET);
const NO_GROUP_ICON: &str = "symbol:square.stack.fill";

pub(crate) fn group_frame(id: gpui::ElementId, padding: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_col()
        .py(px(padding))
        .rounded(px(sidebar::GROUP_RADIUS))
}

pub(crate) fn member_column(sides: (f32, f32), top: f32, bottom: f32) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .pt(px(top))
        .pb(px(bottom))
        .pl(px(sides.0))
        .pr(px(sides.1))
}

pub(crate) fn group_box(fill: Hsla, stroke: Hsla, opacity: f32) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(sidebar::GROUP_RADIUS))
        .bg(fill)
        .border(px(sidebar::GROUP_BORDER))
        .border_color(stroke)
        .opacity(opacity)
}

pub fn group_surface(color: Option<GroupColor>, neutral: (Hsla, Hsla)) -> (Hsla, Hsla, bool) {
    if color == Some(GroupColor::NoColor) {
        return (Hsla::transparent_black(), Hsla::transparent_black(), false);
    }
    match group_tint(color) {
        Some(tint) => (hsla(tint).opacity(0.16), hsla(tint).opacity(0.3), true),
        None => (neutral.0, neutral.1, false),
    }
}

pub fn group_title_color(dark: bool, high_contrast: bool) -> Hsla {
    hsla(match (dark, high_contrast) {
        (true, _) => RgbaColor::WHITE,
        (false, true) => RgbaColor::BLACK,
        (false, false) => RgbaColor::hexa(0x000000D9),
    })
}

pub fn has_own_icon(icon: Option<&str>) -> bool {
    icon.is_some_and(|icon| !icon.trim().is_empty() && icon != NO_GROUP_ICON)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedMark {
    Shared,
    Waiting,
    Error,
}

pub const SHARED_MARK_FRAME: (f32, f32) = (16.0, 10.0);
pub const SHARED_MARK_POINTS: f32 = 10.0;

impl SharedMark {
    pub fn symbol(self) -> &'static str {
        match self {
            SharedMark::Shared => "person.2.fill",
            SharedMark::Waiting => "icloud.and.arrow.down",
            SharedMark::Error => "exclamationmark.icloud",
        }
    }

    pub fn spoken(self) -> &'static str {
        match self {
            SharedMark::Shared => "Shared folder",
            SharedMark::Waiting => "Shared folder, waiting for downloads",
            SharedMark::Error => "Shared folder, can\u{2019}t sync",
        }
    }

    fn fallback(self) -> Icon {
        match self {
            SharedMark::Shared => Icon::PersonPair,
            SharedMark::Waiting | SharedMark::Error => Icon::Warning,
        }
    }
}

pub fn shared_mark(c: &Chrome, group: &TabGroup) -> Option<SharedMark> {
    if !group.pinned || group.parent_id.is_some() {
        return None;
    }
    let status = c.host.sync_status();
    if !status.loaded {
        c.host.sync_command(crate::host::SyncCommand::Refresh);
        return None;
    }
    let folder = status
        .shared_folders
        .iter()
        .find(|f| f.profile_id == group.profile_id && f.group_key == group.pin_key())?;
    Some(match folder.state {
        _ if !folder.reachable => SharedMark::Error,
        crate::host_data::SharedFolderState::Error(_)
        | crate::host_data::SharedFolderState::Missing => SharedMark::Error,
        crate::host_data::SharedFolderState::Waiting(_) => SharedMark::Waiting,
        _ => SharedMark::Shared,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseControl {
    Close,
    Unload,
}

fn open_members(c: &Chrome, group: &TabGroup) -> Vec<TabId> {
    group
        .tab_ids
        .iter()
        .filter(|id| c.state.tab(id.as_str()).is_some_and(|t| t.page.has_page()))
        .cloned()
        .collect()
}

pub fn close_control(c: &Chrome, group: &TabGroup) -> Option<CloseControl> {
    let root = groups::root(&c.state.groups, group.id.as_str())?;
    let pinned = c.state.group(root.as_str()).is_some_and(|g| g.pinned);
    if !pinned {
        return Some(CloseControl::Close);
    }
    (!open_members(c, group).is_empty()).then_some(CloseControl::Unload)
}

pub fn label_of(c: &Chrome, group: &TabGroup) -> String {
    let tabs: Vec<_> = group
        .tab_ids
        .iter()
        .filter_map(|id| c.state.tab(id.as_str()))
        .collect();
    let members: Vec<Member> = tabs
        .iter()
        .map(|t| Member {
            url: &t.url,
            title: &t.title,
        })
        .collect();
    group_label(&group.name, &members)
}

pub(crate) fn folder_or_icon(
    c: &Chrome,
    id: &str,
    icon: Option<&str>,
    color: Option<GroupColor>,
    open: bool,
) -> AnyElement {
    folder_or_icon_ajar(c, id, icon, color, open, false)
}

fn folder_or_icon_ajar(
    c: &Chrome,
    id: &str,
    icon: Option<&str>,
    color: Option<GroupColor>,
    open: bool,
    ajar: bool,
) -> AnyElement {
    let side = c.look.icon_points(sidebar::ROW_FAVICON);
    if let Some(icon) = icon.filter(|i| has_own_icon(Some(i))) {
        let favicon = c.resolve_favicon(favicon_of("", None, Some(icon), ""), &c.window.profile_id);
        return render_favicon(&favicon, side, c.p);
    }
    sidebar_folder_ajar(
        row_id("group-folder", id),
        c.look,
        c.state.settings.folder_style,
        color,
        open,
        ajar,
    )
}

pub(crate) fn sidebar_folder(
    id: gpui::ElementId,
    look: &crate::look::Look,
    style: ardia_state::settings::FolderStyle,
    color: Option<GroupColor>,
    open: bool,
) -> AnyElement {
    sidebar_folder_ajar(id, look, style, color, open, false)
}

fn sidebar_folder_ajar(
    id: gpui::ElementId,
    look: &crate::look::Look,
    style: ardia_state::settings::FolderStyle,
    color: Option<GroupColor>,
    open: bool,
    ajar: bool,
) -> AnyElement {
    let theme = &look.theme;
    let profile_tint = theme.power_up_color.unwrap_or(theme.roles.accent);
    let palette = folder_art::cached_palette(
        group_tint(color),
        look.dark,
        profile_tint,
        style,
        &theme.window_tint,
    );
    folder_art(id, open, look.icon_points(sidebar::ROW_FAVICON), palette)
        .ajar(ajar)
        .into_any_element()
}

fn ghost_folder_art(c: &Chrome, group: &TabGroup) -> Option<crate::sidebar::drag::GhostArt> {
    if group.icon.as_deref().is_some_and(|i| has_own_icon(Some(i))) {
        return None;
    }
    let theme = &c.look.theme;
    let profile_tint = theme.power_up_color.unwrap_or(theme.roles.accent);
    Some(crate::sidebar::drag::GhostArt::Folder {
        id: SharedString::from(format!("ghost-folder:{}", group.id)),
        side: c.look.icon_points(sidebar::ROW_FAVICON),
        palette: folder_art::cached_palette(
            group_tint(group.color),
            c.look.dark,
            profile_tint,
            c.state.settings.folder_style,
            &theme.window_tint,
        ),
    })
}

fn title_measurer(label: SharedString, size: f32, height: f32) -> gpui::Div {
    div().invisible().child(
        fade_label(label, gpui::transparent_black(), size)
            .weight(FontWeight::MEDIUM)
            .line_height(height)
            .hug(),
    )
}

pub(crate) fn group_title(label: SharedString, color: Hsla, size: f32, height: f32) -> gpui::Div {
    let measurer = title_measurer(label.clone(), size, height);
    let shown = fade_label(label, color, size)
        .weight(FontWeight::MEDIUM)
        .line_height(height)
        .cell_inset();
    div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .ml(px(TITLE_BOX_GAP))
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .flex_shrink(1.)
                .min_w_0()
                .h(px(height))
                .pr(px(TITLE_TRAILING))
                .flex()
                .items_center()
                .child(measurer)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .debug_selector(|| "folder-title".into())
                        .child(shown),
                ),
        )
}

fn title(c: &Chrome, group: &TabGroup, label: SharedString) -> AnyElement {
    let color = group_title_color(c.look.dark, c.look.high_contrast);
    let mark = shared_mark(c, group);
    group_title(label, color, c.points(13.), c.points(18.))
        .when_some(mark, |this, mark| {
            let tint = if mark == SharedMark::Error {
                c.p.destructive
            } else {
                color.alpha(0.5)
            };
            this.child(
                div()
                    .id("shared-folder-mark")
                    .a11y(crate::primitives::a11y::Role::Image, mark.spoken())
                    .flex_none()
                    .mr(px(SHARED_MARK_GAP))
                    .w(px(SHARED_MARK_FRAME.0))
                    .h(px(SHARED_MARK_FRAME.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        crate::primitives::icons::symbol_icon(
                            mark.symbol(),
                            mark.fallback(),
                            SHARED_MARK_POINTS,
                            tint,
                        )
                        .weight(crate::icon_picker::symbols::SymbolWeight::Semibold)
                        .fit_within(SHARED_MARK_FRAME.0, SHARED_MARK_FRAME.1),
                    ),
            )
        })
        .child(Chevron {
            group: group.id.clone(),
            open: !group.collapsed,
            color: color.alpha(0.5),
        })
        .into_any_element()
}

pub fn header_hover_key(group: &str) -> GroupId {
    GroupId::new(format!("group-header:{group}"))
}

fn hover_slot(c: &Chrome, group: &TabGroup, renaming: bool) -> AnyElement {
    let over = close_control(c, group)
        .filter(|_| !renaming)
        .map(|control| {
            let (glyph, tip, msg) = match control {
                CloseControl::Close => (
                    Icon::XMark,
                    "Close Group",
                    Msg::Store(Action::CloseGroup {
                        group: group.id.clone(),
                    }),
                ),
                CloseControl::Unload => (
                    Icon::Minus,
                    "Unload Tabs",
                    Msg::Stores(ardia_state::group_unload::unload_group(
                        c.state,
                        &group.id,
                        ardia_state::group_unload::Minus::ShownWhenFolded,
                    )),
                ),
            };
            IconButton::new(row_id("group-close", group.id.as_str()), glyph, c.p)
                .selector("group-close")
                .glyph(10.)
                .square(HOVER_SLOT, 6.)
                .color(c.p.icon)
                .fills(c.p.toolbar_hover, c.p.toolbar_pressed)
                .tooltip(tip, c.p)
                .on_click({
                    let click = c.emit.click(msg);
                    move |e, w, cx| {
                        cx.stop_propagation();
                        click(e, w, cx);
                    }
                })
                .into_any_element()
        });
    let rest = (!renaming)
        .then(|| MeetingLabel {
            host: Arc::clone(c.host),
            group: group.id.to_string(),
            p: *c.p,
        })
        .map(IntoElement::into_any_element);
    crate::sidebar::live_folders::HoverSwap {
        key: header_hover_key(group.id.as_str()),
        rest,
        over,
    }
    .into_any_element()
}

pub const WIGGLE_STEP_MS: u64 = 100;
pub const WIGGLE: [f32; 6] = [1.0, -1.0, 0.8, -0.6, 0.3, 0.0];
pub const WIGGLE_DEGREES: f32 = 4.0;

pub fn wiggle_value(elapsed_ms: f32) -> Option<f32> {
    let step = WIGGLE_STEP_MS as f32;
    let index = (elapsed_ms / step).floor().max(0.0) as usize;
    let to = *WIGGLE.get(index)?;
    let from = if index == 0 { 0.0 } else { WIGGLE[index - 1] };
    let t = (elapsed_ms - index as f32 * step) / step;
    let eased = if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    };
    Some(from + (to - from) * eased)
}

thread_local! {
    static WIGGLES: std::cell::RefCell<(crate::live::WiggleMarks, std::collections::HashMap<String, std::time::Instant>)> =
        std::cell::RefCell::new(Default::default());
}

#[derive(IntoElement)]
struct WiggleTitle {
    host: Arc<dyn crate::UiHost>,
    group: String,
    child: AnyElement,
}

impl RenderOnce for WiggleTitle {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let minutes_left = self.host.live().and_then(|live| {
            let meeting = live.meeting_groups.get(&self.group)?;
            let end = meeting.end.filter(|_| meeting.ended_at.is_none())?;
            Some((end - now) as f64 / 60_000.0)
        });
        let started = WIGGLES.with(|cell| {
            let mut cell = cell.borrow_mut();
            let (marks, started) = &mut *cell;
            if let Some(left) = minutes_left
                && marks.due(&self.group, left)
            {
                started.insert(self.group.clone(), crate::sidebar::motion_clock::now());
            }
            started.get(&self.group).copied()
        });
        let value = started
            .and_then(|at| {
                wiggle_value(crate::sidebar::motion_clock::since(at).as_secs_f32() * 1000.0)
            })
            .unwrap_or(0.0);
        if value != 0.0
            || started.is_some_and(|at| crate::sidebar::motion_clock::since(at).as_millis() < 600)
        {
            window.request_animation_frame();
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .rotate(gpui::radians((value * WIGGLE_DEGREES).to_radians()))
            .child(self.child)
    }
}

#[derive(IntoElement)]
struct MeetingLabel {
    host: Arc<dyn crate::UiHost>,
    group: String,
    p: crate::look::Palette,
}

thread_local! {
    static MEETING_TICK: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

impl RenderOnce for MeetingLabel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let live = self.host.live();
        let meeting = live
            .as_ref()
            .and_then(|l| l.meeting_groups.get(&self.group))
            .filter(|m| m.ended_at.is_none() && m.end.is_some());
        if meeting.is_some() {
            let due = MEETING_TICK.with(|t| {
                let now = motion_clock::now();
                let due = t.get().is_none_or(|at| now >= at);
                if due {
                    t.set(Some(now + std::time::Duration::from_secs(5)));
                }
                due
            });
            if due {
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(5))
                            .await;
                        let _ = cx.update(|window, _| window.refresh());
                    })
                    .detach();
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        div().children(
            live.as_ref()
                .and_then(|l| crate::live::views::meeting_time_label(&self.p, l, &self.group, now)),
        )
    }
}

pub(crate) fn group_header(id: gpui::ElementId) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group(GROUP_HEADER)
        .relative()
        .flex_none()
        .h(px(sidebar::row_height()))
        .pl(px(sidebar::ROW_CONTENT_LEFT))
        .pr(px(sidebar::ROW_TRAILING))
        .rounded(px(GROUP_INNER_RADIUS))
        .flex()
        .items_center()
}

fn header(c: &Chrome, group: &TabGroup, children: &[Entry], label: SharedString) -> AnyElement {
    let p = *c.p;
    let collapsed = group.collapsed;
    let renaming = matches!(&c.ui.rename, Some(RenameTarget::Group(id)) if *id == group.id);
    let shows_extra = collapsed && shows_extra_tabs(c.state, c.window.id.as_str(), group, children);
    let holds_a_shown_tab =
        kept_children(c.state, c.window.id.as_str(), group, children).contains(&true);
    let toggle = Msg::Store(Action::UpdateGroup {
        group: group.id.clone(),
        patch: if !collapsed || !shows_extra {
            GroupPatch {
                collapsed: Some(!collapsed),
                ..GroupPatch::default()
            }
        } else {
            GroupPatch {
                shown_tab_ids: Some(Vec::new()),
                ..GroupPatch::default()
            }
        },
    });
    let emit = c.emit.clone();
    let id = group.id.clone();
    let into_now =
        crate::sidebar::drag::snapshot_into(c.window.id.as_str()).as_ref() == Some(&group.id);
    let lead = group
        .tab_ids
        .first()
        .and_then(|id| c.state.tab(id.as_str()))
        .cloned();
    let drag_source = lead.filter(|_| !renaming).map(|lead| {
        let mut ghost = crate::sidebar::drag::Ghost::new(
            c,
            &lead,
            crate::sidebar::drag::DragKind::Group,
            crate::sidebar::drag::row_ghost_width(c),
            sidebar::pinned_tile_height() * 1.5,
        );
        ghost.title = label.clone();
        ghost.art = ghost_folder_art(c, group);
        if let Some(icon) = group.icon.as_deref().filter(|i| has_own_icon(Some(i))) {
            ghost.favicon =
                c.resolve_favicon(favicon_of("", None, Some(icon), ""), &c.window.profile_id);
        }
        let members: std::collections::HashSet<TabId> = group.tab_ids.iter().cloned().collect();
        let height = crate::sidebar::model::entry_height(
            c.state,
            c.window.id.as_str(),
            &crate::sidebar::model::Entry::Group {
                group: Arc::new(group.clone()),
                depth: 0,
                count: children.len(),
                children: children.to_vec(),
            },
        );
        (
            crate::sidebar::tab_row::drag_payload(c, &lead),
            ghost,
            members,
            height,
            crate::sidebar::drag::DropContext::new(c),
        )
    });
    group_header(row_id("group", group.id.as_str()))
        .a11y_button(label.clone())
        .aria_expanded(!collapsed)
        .debug_selector(|| "group-header".into())
        .when(!renaming, |this| this.on_click(c.emit.click(toggle)))
        .when_some(
            drag_source,
            |this, (payload, ghost, members, height, drops)| {
                let key = c.window.id.as_str().to_owned();
                let press_key = key.clone();
                let group_id = group.id.clone();
                let lead = payload.tab.clone();
                this.on_mouse_down(MouseButton::Left, move |event, _, _| {
                    crate::sidebar::drag::note_press(&press_key, event.position)
                })
                .on_drag(payload, move |_, grab, window, cx| {
                    crate::sidebar::drag::begin(
                        &key,
                        &lead,
                        crate::sidebar::drag::DragKind::Group,
                        &drops,
                        grab,
                        &ghost,
                    );
                    crate::sidebar::drag::begin_group(
                        &key,
                        &group_id,
                        members.clone(),
                        f32::from(px(height)),
                    );
                    window.refresh();
                    let mut ghost = ghost.clone();
                    ghost.card = ghost.card.snapped(window);
                    let ghost = ghost.view();
                    cx.new(|_| ghost)
                })
            },
        )
        .map(|this| group_panel_card(this, c, group, collapsed && !renaming))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::Menu(Some((MenuTarget::Group(id.clone()), event.position))),
                window,
                cx,
            );
        })
        .on_drag_move({
            let key = c.window.id.as_str().to_owned();
            let group = group.id.clone();
            let groups_now = std::sync::Arc::clone(&c.state.groups);
            let current =
                crate::sidebar::drag::page_of(c.sections.profile.as_ref(), &c.window.profile_id).1;
            move |event: &gpui::DragMoveEvent<TabDrag>, window, cx| {
                if !current {
                    return;
                }
                let bounds = event.bounds;
                let y = f32::from(event.event.position.y);
                let dragged_group = crate::sidebar::drag::dragged_group(&key);
                let nests = dragged_group.as_ref().is_none_or(|dragged| {
                    ardia_state::actions::can_move_group(&groups_now, dragged, None, Some(&group))
                });
                let x = event.event.position.x;
                let shift = crate::sidebar::drag::header_shown_shift(&key, &group);
                let held = crate::sidebar::drag::snapshot_into(&key);
                let lit = held.as_ref() == Some(&group);
                let slop = if lit {
                    f32::from(crate::scale::px(
                        crate::sidebar::drag::INTO_GROUP_HYSTERESIS,
                    ))
                } else {
                    0.0
                };
                let height = f32::from(bounds.size.height);
                let top = f32::from(bounds.origin.y);
                let over = (collapsed || dragged_group.is_some())
                    && nests
                    && crate::sidebar::drag::dragged_folder(&key).is_none()
                    && !crate::sidebar::drag::over_top_apps(&key)
                    && x >= bounds.left()
                    && x <= bounds.right()
                    && crate::sidebar::drag::into_group_band(top + shift, height, y, slop);
                let next = if over {
                    Some(group.clone())
                } else if held.as_ref() == Some(&group) {
                    None
                } else {
                    return;
                };
                if crate::sidebar::drag::note_into(&key, next) {
                    crate::sidebar::drag::retarget(&key, window, cx);
                    window.refresh();
                }
            }
        })
        .on_drop({
            let emit = c.emit.clone();
            let group = group.id.clone();
            let drops = crate::sidebar::drag::DropContext::new(c);
            let key = c.window.id.as_str().to_owned();
            move |drag: &TabDrag, window, cx| {
                if !drops.current
                    || crate::sidebar::drag::snapshot_into(&key).as_ref() != Some(&group)
                {
                    drops.drop(drag, window, cx);
                    return;
                }
                let dragged_group = crate::sidebar::drag::dragged_group(&key);
                let carried = crate::sidebar::drag::carried_tabs(&key, drag.dragged());
                crate::sidebar::drag::end(&key);
                let msgs = match dragged_group {
                    Some(dragged) => vec![Msg::Store(Action::MoveGroup {
                        group: dragged,
                        before: None,
                        pinned: false,
                        parent: Some(group.clone()),
                    })],
                    None => drops.into_group(carried, &group),
                };
                for msg in msgs {
                    emit.send(msg, window, cx);
                }
            }
        })
        .when(into_now, |this| this.bg(p.tab_pressed))
        .child(folder_or_icon_ajar(
            c,
            group.id.as_str(),
            group.icon.as_deref(),
            group.color,
            !collapsed || into_now,
            collapsed && holds_a_shown_tab,
        ))
        .child(if renaming {
            div()
                .flex_1()
                .min_w_0()
                .ml(px(TITLE_GAP))
                .debug_selector(|| "rename-input".into())
                .child(c.rename_input.clone())
                .into_any_element()
        } else {
            WiggleTitle {
                host: Arc::clone(c.host),
                group: group.id.to_string(),
                child: title(c, group, label),
            }
            .into_any_element()
        })
        .child(hover_slot(c, group, renaming))
        .into_any_element()
}

pub(crate) const KEPT_GROUP_PANELS: usize = 4;

struct GroupPanelBody {
    window: String,
    key: TabId,
    view: gpui::AnyView,
    field: Option<gpui::FocusHandle>,
}

crate::window::forget::window_state! {
    static GROUP_PANELS: Vec<GroupPanelBody> where |body: &GroupPanelBody, window: &str| body.window == window;
    static SHOWN_BLOCKS: std::collections::HashMap<(String, GroupId), gpui::Bounds<gpui::Pixels>>;
    static FIRST_PAINTS: std::collections::HashMap<(String, GroupId), std::time::Instant>;
    static CLIPPED_BLOCKS: std::collections::HashSet<(String, GroupId)>;
}

pub(crate) fn remember_group_panel(
    window: &str,
    key: TabId,
    view: gpui::AnyView,
    field: Option<gpui::FocusHandle>,
) {
    GROUP_PANELS.with(|panels| {
        let mut panels = panels.borrow_mut();
        panels.retain(|body| body.window != window || body.key != key);
        panels.push(GroupPanelBody {
            window: window.to_owned(),
            key,
            view,
            field,
        });
        let mut idle = panels
            .iter()
            .filter(|body| !crate::sidebar::hover_card::holds_card(&body.window, &body.key))
            .count();
        panels.retain(|body| {
            if idle <= KEPT_GROUP_PANELS
                || crate::sidebar::hover_card::holds_card(&body.window, &body.key)
            {
                return true;
            }
            idle -= 1;
            false
        });
    });
}

fn group_panel_field(window: &str, key: &TabId) -> Option<gpui::FocusHandle> {
    GROUP_PANELS.with(|panels| {
        panels
            .borrow()
            .iter()
            .find(|body| body.window == window && &body.key == key)
            .and_then(|body| body.field.clone())
    })
}

fn forget_group_panel(window: &str, key: &TabId) {
    GROUP_PANELS.with(|panels| {
        panels
            .borrow_mut()
            .retain(|body| body.window != window || &body.key != key)
    });
}

fn put_away_group_panel(window_key: String, key: TabId) -> AnyElement {
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            window.defer(cx, move |window, cx| {
                crate::sidebar::hover_card::clear_tab(&window_key, &key, window, cx);
                forget_group_panel(&window_key, &key);
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

fn group_panel_body(window: &str, key: &TabId) -> Option<gpui::AnyView> {
    GROUP_PANELS.with(|panels| {
        panels
            .borrow()
            .iter()
            .find(|body| body.window == window && &body.key == key)
            .map(|body| body.view.clone())
    })
}

#[cfg(test)]
pub(crate) fn group_panel_rows(window: &str, key: &TabId, cx: &App) -> Option<Vec<TabId>> {
    group_panel_body(window, key)?
        .downcast::<panel::GroupPanel>()
        .ok()
        .map(|panel| panel.read(cx).row_ids())
}

#[cfg(test)]
pub(crate) fn group_panel_palette(
    window: &str,
    key: &TabId,
    cx: &App,
) -> Option<crate::look::Palette> {
    group_panel_body(window, key)?
        .downcast::<panel::GroupPanel>()
        .ok()
        .map(|panel| panel.read(cx).palette())
}

#[cfg(test)]
pub(crate) fn group_panel_selected_row(window: &str, key: &TabId, cx: &App) -> Option<TabId> {
    group_panel_body(window, key)?
        .downcast::<panel::GroupPanel>()
        .ok()
        .and_then(|panel| panel.read(cx).selected_row())
}

#[cfg(test)]
pub(crate) fn group_panel_search_input(
    window: &str,
    key: &TabId,
    cx: &App,
) -> Option<gpui::Entity<crate::primitives::text_input::TextInput>> {
    group_panel_body(window, key)?
        .downcast::<panel::GroupPanel>()
        .ok()
        .map(|panel| panel.read(cx).field_input())
}

#[cfg(test)]
pub(crate) fn group_panel_query(window: &str, key: &TabId, cx: &App) -> Option<String> {
    group_panel_body(window, key)?
        .downcast::<panel::GroupPanel>()
        .ok()
        .map(|panel| panel.read(cx).query().to_owned())
}

#[cfg(test)]
pub(crate) fn group_panel_input_focused(
    window_key: &str,
    key: &TabId,
    window: &Window,
    cx: &App,
) -> bool {
    group_panel_body(window_key, key)
        .and_then(|view| view.downcast::<panel::GroupPanel>().ok())
        .is_some_and(|panel| panel.read(cx).input_focused(window, cx))
}

#[cfg(test)]
pub(crate) fn group_panel_count() -> usize {
    GROUP_PANELS.with(|panels| panels.borrow().len())
}

const GROUP_PANEL_KEY: &str = "group-panel:";

pub fn group_panel_key(group: &GroupId) -> TabId {
    TabId::new(format!("{GROUP_PANEL_KEY}{}", group.as_str()))
}

pub fn is_group_panel_key(key: &TabId) -> bool {
    key.as_str().starts_with(GROUP_PANEL_KEY)
}

fn group_panel_card(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    group: &TabGroup,
    shows_panel: bool,
) -> gpui::Stateful<gpui::Div> {
    let hover_key = header_hover_key(group.id.as_str());
    let redraw = crate::window::panes::redraw_part();
    let header_hover = move |hovered: &bool, window: &mut Window, cx: &mut App| {
        group_ui(window, cx).set_hovered(&hover_key, Vec::new(), *hovered);
        redraw.run(window, cx);
    };
    let key = group_panel_key(&group.id);
    if !shows_panel {
        let window_key = c.window.id.as_str().to_owned();
        let stale = crate::sidebar::hover_card::holds_card(&window_key, &key);
        return row
            .on_hover(crate::sidebar::scroll_hold::held_hover(
                window_key.clone(),
                format!("group-header:{}", group.id),
                header_hover,
            ))
            .when(stale, |this| {
                this.child(put_away_group_panel(window_key, key))
            });
    }
    let state = c.state.clone();
    let host = Arc::clone(c.host);
    let emit = c.emit.clone();
    let surface = c.surface();
    let p = *surface.p;
    let glass = surface.look.glass.then(|| surface.look.clone());
    let group_id = group.id.clone();
    let build_key = key.clone();
    let build_window = c.window.id.as_str().to_owned();
    let also = move |hovered: &bool, window: &mut Window, cx: &mut App| {
        header_hover(hovered, window, cx);
        if !*hovered {
            return;
        }
        let rows = panel::panel_rows(&state, group_id.as_str());
        let favicons = rows
            .iter()
            .filter_map(|row| state.tab(row.id.as_str()))
            .map(|t| {
                let favicon = favicon_of(
                    &t.url,
                    t.favicon.as_deref(),
                    t.custom_icon.as_deref(),
                    &t.label(),
                );
                (
                    t.id.clone(),
                    crate::primitives::favicon::resolve_tab_favicon(
                        favicon,
                        &t.url,
                        t.live.engine_tab_id.is_some(),
                        host.as_ref(),
                        &t.profile_id,
                    ),
                )
            })
            .collect();
        let presented = group_panel_body(&build_window, &build_key)
            .filter(|_| crate::sidebar::hover_card::presents(&build_window, &build_key))
            .and_then(|view| view.downcast::<panel::GroupPanel>().ok());
        if let Some(panel) = presented {
            panel.update(cx, |panel, cx| {
                panel.refresh(rows, favicons, (p, glass.clone()), cx)
            });
            return;
        }
        let view = panel::GroupPanel::build(
            rows,
            favicons,
            emit.clone(),
            (p, glass.clone()),
            (build_window.clone(), build_key.clone()),
            window,
            cx,
        );
        let field = view
            .clone()
            .downcast::<panel::GroupPanel>()
            .ok()
            .map(|panel| panel.read(cx).field(cx));
        remember_group_panel(&build_window, build_key.clone(), view, field);
    };
    let body_key = key.clone();
    let body_window = c.window.id.as_str().to_owned();
    let leave_key = key.clone();
    let leave_window = c.window.id.as_str().to_owned();
    let leave_emit = c.emit.clone();
    let on_leave: crate::sidebar::hover_card::LeaveHook =
        std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            if let Some(field) = group_panel_field(&leave_window, &leave_key) {
                leave_emit.defer(Msg::ReturnHoverFieldFocus(field), window, cx);
            }
        });
    crate::sidebar::hover_card::attach_panel(
        row,
        c,
        &key,
        panel::WIDTH,
        also,
        Some(on_leave),
        move || {
            group_panel_body(&body_window, &body_key)
                .map_or_else(|| div().into_any_element(), |view| view.into_any_element())
        },
    )
}

pub fn entry(c: &Chrome, entry: &Entry) -> AnyElement {
    match entry {
        Entry::Tab { tab, .. } => {
            let live = crate::sidebar::tab_row::row_in_motion(c, &tab.id);
            let tab = Arc::clone(tab);
            let wraps = crate::chrome_slots::revision(crate::chrome_slots::SlotId::SidebarTabRow);
            crate::window::parts::tab_keyed_part(
                c,
                SharedString::from(format!("row:{}", tab.id.as_str())),
                crate::window::parts::tab_deps([&tab]) ^ wraps.rotate_left(29),
                live,
                move |c| {
                    crate::chrome_slots::compose(
                        crate::chrome_slots::SlotId::SidebarTabRow,
                        c.window.id.as_str(),
                        Some(tab.id.as_str()),
                        || tab_row(c, &tab, 0),
                    )
                },
            )
        }
        Entry::Split { split, tabs, depth } => {
            let live = crate::sidebar::tab_row::row_in_motion(
                c,
                &crate::sidebar::drag::split_row_key(split.id.as_str()),
            ) || tabs.iter().any(|t| {
                crate::sidebar::tab_badge_motion::tab_in_motion(c.window.id.as_str(), &t.id)
            });
            let split = Arc::clone(split);
            let tabs = tabs.clone();
            let inset = *depth as f32 * (MEMBER_SIDES.0 + MEMBER_SIDES.1);
            let width = (super::sidebar_inner_width(c) - inset).max(0.0);
            let deps = crate::window::parts::tab_deps(&tabs)
                ^ (Arc::as_ptr(&split) as usize as u64).rotate_left(17);
            crate::window::parts::tab_keyed_part(
                c,
                SharedString::from(format!("split:{}", split.id)),
                deps,
                live,
                move |c| split_row(c, &split, &tabs, width),
            )
        }
        Entry::Group {
            group, children, ..
        } => group_block(c, group, children),
    }
}

pub(crate) struct FoldMember {
    pub(crate) element: AnyElement,
    pub(crate) height: f32,
    pub(crate) kept: bool,
}

#[derive(IntoElement)]
pub(crate) struct GroupBlock {
    pub(crate) window_key: String,
    pub(crate) id: GroupId,
    pub(crate) ancestors: Vec<GroupId>,
    pub(crate) collapsed: bool,
    pub(crate) fill: Hsla,
    pub(crate) stroke: Hsla,
    pub(crate) at_rest: bool,
    pub(crate) active_indicator: Option<AnyElement>,
    pub(crate) header: AnyElement,
    pub(crate) members: Vec<FoldMember>,
    pub(crate) first_gap: [f32; 2],
    pub(crate) fold_sides: (f32, f32),
    pub(crate) pad_bottom: Option<f32>,
    pub(crate) pad_y: f32,
}

thread_local! {
    static NESTED_BAND: std::cell::Cell<Option<(f32, f32)>> = const { std::cell::Cell::new(None) };
}

pub fn group_block(c: &Chrome, group: &Arc<TabGroup>, children: &[Entry]) -> AnyElement {
    let (fill, stroke, at_rest) = group_surface(group.color, (c.p.group_box, c.p.group_stroke));
    let window = c.window.id.as_str();
    let kept = kept_children(c.state, window, group, children);
    let first_kept = children
        .iter()
        .zip(&kept)
        .find(|(_, k)| **k)
        .map(|(e, _)| e);
    let ancestors = groups::ancestors(&c.state.groups, group.id.as_str());
    let inherited = NESTED_BAND.with(std::cell::Cell::get);
    let band = (!group.collapsed && children.len() > 1)
        .then(|| {
            if !ancestors.is_empty() {
                return inherited;
            }
            let item = format!("group:{}", group.id);
            let page = format!("{window}:{}", c.window.profile_id);
            crate::primitives::virtual_list::band(&format!("sidebar-rows:{page}"), &item).or_else(
                || crate::primitives::virtual_list::band(&format!("sidebar-pinned:{page}"), &item),
            )
        })
        .flatten();
    let mut held = crate::sidebar::motion_rows(c);
    held.tabs.extend(c.active.map(|tab| tab.id.clone()));
    let mut top = sidebar::GROUP_BORDER + sidebar::row_height() + head_gap(children.first());
    let members = children
        .iter()
        .zip(&kept)
        .map(|(child, kept)| {
            let height = entry_height(c.state, window, child);
            let member_top = top;
            let skip = crate::primitives::virtual_list::outside_band(band, top, height)
                && !held.holds(child);
            top += height + sidebar::row_gap();
            FoldMember {
                element: if skip {
                    div().flex_none().h(px(height)).into_any_element()
                } else {
                    let below = band.map(|(lo, hi)| (lo - member_top, hi - member_top));
                    let outer = NESTED_BAND.with(|cell| cell.replace(below));
                    let element = entry(c, child);
                    NESTED_BAND.with(|cell| cell.set(outer));
                    element
                },
                height,
                kept: *kept,
            }
        })
        .collect();
    let label = SharedString::from(label_of(c, group));
    let profile = c
        .sections
        .profile
        .as_ref()
        .unwrap_or(&c.window.profile_id)
        .as_str();
    let outer = list_motion::origin_key(profile, ancestors.first().map(|g| g.as_str()));
    let inner = list_motion::origin_key(profile, Some(group.id.as_str()));
    let active_indicator = c
        .active
        .filter(|active_tab| {
            c.state
                .group_of(active_tab.id.as_str())
                .is_some_and(|g| g.id == group.id)
        })
        .and_then(|_| crate::sidebar::active_indicator::current_vertical_glide(window, profile))
        .filter(|glide| glide.in_group)
        .and_then(|glide| {
            let (origin_left, origin_top) = list_motion::origin_point(window, &inner)?;
            Some(crate::sidebar::vertical_indicator_element(
                c,
                glide,
                origin_left,
                origin_top - f32::from(px(sidebar::GROUP_BORDER)),
            ))
        });
    let block = GroupBlock {
        window_key: c.window.id.as_str().to_owned(),
        id: group.id.clone(),
        ancestors,
        collapsed: group.collapsed,
        fill,
        stroke,
        at_rest,
        active_indicator,
        header: div()
            .relative()
            .child(list_motion::origin_probe(window, &inner))
            .child({
                let live = crate::sidebar::tab_row::list_in_motion(c);
                let group = Arc::clone(group);
                let children = children.to_vec();
                crate::window::parts::sidebar_part(
                    c,
                    SharedString::from(format!("group-header:{}", group.id)),
                    0,
                    live,
                    move |c| header(c, &group, &children, label.clone()),
                )
            })
            .into_any_element(),
        members,
        first_gap: [head_gap(children.first()), head_gap(first_kept)],
        fold_sides: MEMBER_SIDES,
        pad_bottom: None,
        pad_y: sidebar::GROUP_BORDER,
    }
    .into_any_element();
    let block = match crate::sidebar::drag_motion::group_room(window, &group.id) {
        Some(room) => div()
            .flex_none()
            .opacity(0.)
            .when_some(room.height, |this, height| {
                this.h(gpui::Pixels::from(height)).overflow_hidden()
            })
            .when(room.moving, |this| {
                this.child(crate::sidebar::tab_row::frame_pump())
            })
            .child(block)
            .into_any_element(),
        None => block,
    };
    let slid = list_motion::sliding(
        window,
        &ardia_state::TabId::from(format!("~group:{}", group.id.as_str()).as_str()),
        &outer,
        !crate::sidebar::pager::paging(window),
        Pushed {
            window: window.to_owned(),
            group: group.id.clone(),
            child: block,
        }
        .into_any_element(),
    )
    .into_any_element();
    let room = crate::sidebar::drag_motion::row_room(
        window,
        &crate::sidebar::drag_motion::group_row_key(&group.id),
    )
    .filter(|room| room.above > 0.0 || room.below > 0.0);
    match room {
        Some(room) => div()
            .flex_none()
            .flex()
            .flex_col()
            .when(room.above > 0.0, |this| {
                this.child(crate::sidebar::drag::gap_of(room.above))
            })
            .child(slid)
            .when(room.below > 0.0, |this| {
                this.child(crate::sidebar::drag::gap_of(room.below))
            })
            .when(room.moving, |this| {
                this.child(crate::sidebar::tab_row::frame_pump())
            })
            .into_any_element(),
        None => slid,
    }
}

fn newly_shown(window: &str, group: &GroupId) -> bool {
    let reach =
        std::time::Duration::from_millis(list_motion::SLIDE_MS + list_motion::EMERGE_SLACK_MS);
    FIRST_PAINTS.with(|paints| {
        let mut paints = paints.borrow_mut();
        if paints.len() > 512 {
            paints.retain(|_, at| crate::sidebar::motion_clock::since(*at) < reach);
        }
        let at = *paints
            .entry((window.to_owned(), group.clone()))
            .or_insert_with(crate::sidebar::motion_clock::now);
        crate::sidebar::motion_clock::since(at) < reach
    })
}

pub fn take_shown_blocks(window: &str) -> Vec<(GroupId, gpui::Bounds<gpui::Pixels>)> {
    SHOWN_BLOCKS.with(|shown| {
        let mut out = Vec::new();
        shown.borrow_mut().retain(|(w, group), bounds| {
            let here = w == window;
            if here {
                out.push((group.clone(), *bounds));
            }
            !here
        });
        out
    })
}

pub fn take_clipped_blocks(window: &str) -> Vec<GroupId> {
    CLIPPED_BLOCKS.with(|clipped| {
        let mut out = Vec::new();
        clipped.borrow_mut().retain(|(w, group)| {
            let here = w == window;
            if here {
                out.push(group.clone());
            }
            !here
        });
        out
    })
}

pub fn pushed_bounds(bounds: gpui::Bounds<gpui::Pixels>, push: f32) -> gpui::Bounds<gpui::Pixels> {
    let height = (f32::from(bounds.size.height) + push.min(0.0)).max(0.0);
    gpui::Bounds::new(
        bounds.origin,
        gpui::size(bounds.size.width, gpui::Pixels::from(height)),
    )
}

pub const PUSH_MASK_REACH: f32 = 10_000.0;

fn push_mask(shown: gpui::Bounds<gpui::Pixels>) -> gpui::Bounds<gpui::Pixels> {
    let reach = gpui::Pixels::from(PUSH_MASK_REACH);
    gpui::Bounds::new(
        gpui::point(shown.origin.x - reach, shown.origin.y - reach),
        gpui::size(shown.size.width + reach * 2.0, shown.size.height + reach),
    )
}

struct Pushed {
    window: String,
    group: GroupId,
    child: AnyElement,
}

impl gpui::Element for Pushed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let push = if newly_shown(&self.window, &self.group) {
            list_motion::push_above(
                &self.window,
                f32::from(bounds.left()),
                f32::from(bounds.right()),
                f32::from(bounds.bottom()),
            )
        } else {
            0.0
        };
        let shown = pushed_bounds(bounds, push);
        let visible = shown.intersect(&window.content_mask().bounds);
        if visible.size.height < shown.size.height {
            CLIPPED_BLOCKS.with(|clipped| {
                clipped
                    .borrow_mut()
                    .insert((self.window.clone(), self.group.clone()))
            });
        }
        SHOWN_BLOCKS.with(|blocks| {
            blocks
                .borrow_mut()
                .insert((self.window.clone(), self.group.clone()), visible)
        });
        if push < 0.0 {
            window.request_animation_frame();
            let mask = push_mask(shown);
            window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
                crate::window::parts::paint_under_moving_clip(|| self.child.paint(window, cx))
            });
        } else {
            self.child.paint(window, cx);
        }
    }
}

struct FoldDeficit {
    points: f32,
    ancestors: Vec<GroupId>,
    at: std::time::Instant,
}

thread_local! {
    static FOLD_DEFICITS: std::cell::RefCell<std::collections::HashMap<GroupId, FoldDeficit>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub const FOLD_DEFICIT_FRESH: std::time::Duration = std::time::Duration::from_millis(100);

fn note_fold_deficit(group: &GroupId, ancestors: &[GroupId], deficit: Option<f32>) {
    FOLD_DEFICITS.with(|deficits| {
        let mut deficits = deficits.borrow_mut();
        match deficit {
            Some(points) => {
                deficits.insert(
                    group.clone(),
                    FoldDeficit {
                        points,
                        ancestors: ancestors.to_vec(),
                        at: crate::sidebar::motion_clock::now(),
                    },
                );
            }
            None => {
                deficits.remove(group);
            }
        }
    });
}

pub fn fold_deficit(
    state: &ardia_state::BrowserState,
    window: &str,
    profile: &ardia_state::ProfileId,
) -> Option<f32> {
    FOLD_DEFICITS.with(|deficits| {
        let mut deficits = deficits.borrow_mut();
        deficits.retain(|_, d| crate::sidebar::motion_clock::since(d.at) < FOLD_DEFICIT_FRESH);
        let outermost: Vec<f32> = deficits
            .iter()
            .filter(|(id, _)| {
                state
                    .group(id.as_str())
                    .is_some_and(|g| g.window_id.as_str() == window && &g.profile_id == profile)
            })
            .filter(|(_, d)| !d.ancestors.iter().any(|a| deficits.contains_key(a)))
            .map(|(_, d)| d.points)
            .collect();
        (!outermost.is_empty()).then(|| outermost.iter().sum())
    })
}

pub(crate) fn fold_reach(window_height: f32, pad_top: f32) -> f32 {
    (window_height - pad_top).max(0.0)
}

pub(crate) fn glide_pad(first_gap: [f32; 2], open: f32) -> f32 {
    first_gap[1] + (first_gap[0] - first_gap[1]) * open
}

pub(crate) fn glide_shares(
    members: &[FoldMember],
    gap: f32,
    reach: f32,
    collapsed: bool,
    open: f32,
) -> Vec<f32> {
    let mut top = 0.0;
    members
        .iter()
        .map(|m| {
            let in_reach = top < reach;
            top += m.height + gap;
            match (m.kept, in_reach, collapsed) {
                (true, _, _) => 1.0,
                (false, true, _) => open,
                (false, false, true) => 0.0,
                (false, false, false) => 1.0,
            }
        })
        .collect()
}

#[derive(IntoElement)]
struct Chevron {
    group: GroupId,
    open: bool,
    color: Hsla,
}

#[cfg(test)]
thread_local! {
    pub(crate) static CHEVRON_DRAWN: std::cell::RefCell<std::collections::HashMap<GroupId, f32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub(crate) fn disclosure(color: Hsla, open: f32) -> AnyElement {
    glyphs::turned(
        glyphs::CHEVRON_DOWN,
        CHEVRON_BOX,
        color,
        -std::f32::consts::FRAC_PI_2 * (1.0 - open),
    )
    .into_any_element()
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, moving) = group_ui(window, cx).open(&self.group, self.open);
        if moving {
            window.request_animation_frame();
        }
        #[cfg(test)]
        CHEVRON_DRAWN.with(|drawn| drawn.borrow_mut().insert(self.group.clone(), open));
        disclosure(self.color, open)
    }
}

impl RenderOnce for GroupBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        motion::unhover_on_mount(&self.id, window, cx);
        let ui = group_ui(window, cx);
        let (open, moving) = ui.open(&self.id, !self.collapsed);
        let shown = ui.innermost(&self.id) || self.at_rest;
        let (opacity, fading) = ui.box_opacity(&self.id, shown);
        if moving || fading {
            window.request_animation_frame();
        }
        let gap = sidebar::row_gap();
        let any_kept = self.members.iter().any(|m| m.kept);
        if moving && any_kept {
            group_ui(window, cx).keeps_rows(&self.id);
        }
        let target_count = if self.collapsed {
            self.members.iter().filter(|m| m.kept).count()
        } else {
            self.members.len()
        };
        let pad_top = if self.collapsed && any_kept {
            self.first_gap[1]
        } else {
            self.first_gap[0]
        };
        let pad_bottom = self
            .pad_bottom
            .unwrap_or_else(|| members_pad_bottom(target_count));
        let folding = any_kept && (self.collapsed || moving);
        let shown_members: Vec<FoldMember> = if moving || !self.collapsed {
            self.members
        } else {
            self.members.into_iter().filter(|m| m.kept).collect()
        };
        let total = pad_top
            + pad_bottom
            + shown_members.iter().map(|m| m.height).sum::<f32>()
            + gap * shown_members.len().saturating_sub(1) as f32;
        let gliding = folding && moving;
        let pad_top = if gliding {
            glide_pad(self.first_gap, open)
        } else {
            pad_top
        };
        let reach = fold_reach(crate::scale::points(window.viewport_size().height), pad_top);
        let shares = glide_shares(&shown_members, gap, reach, self.collapsed, open);
        if !self.ancestors.is_empty() {
            group_ui(window, cx).nests(&self.id, &self.ancestors);
        }
        if moving && total > reach {
            group_ui(window, cx).caps(&self.id);
        }
        let device = crate::scale::current() * window.scale_factor();
        let pitch = |m: &FoldMember, share: f32| snap_to_device((m.height + gap) * share, device);
        let glide_height = gliding.then(|| {
            snap_to_device(pad_top, device) + snap_to_device(pad_bottom, device)
                - snap_to_device(gap, device)
                + shown_members
                    .iter()
                    .zip(&shares)
                    .map(|(m, share)| pitch(m, *share))
                    .sum::<f32>()
        });
        let deficit = if !moving || shown_members.is_empty() {
            None
        } else if let Some(now) = glide_height {
            let rest: Vec<f32> = shown_members
                .iter()
                .filter(|m| !self.collapsed || m.kept)
                .map(|m| m.height)
                .collect();
            let rest_pad = if self.collapsed {
                self.first_gap[1]
            } else {
                self.first_gap[0]
            };
            Some(
                rest_pad
                    + pad_bottom
                    + rest.iter().sum::<f32>()
                    + gap * rest.len().saturating_sub(1) as f32
                    - now,
            )
        } else {
            let rest = if self.collapsed { 0.0 } else { total };
            Some(rest - total.min(reach) * open)
        };
        note_fold_deficit(&self.id, &self.ancestors, deficit);
        let fold = (!shown_members.is_empty()).then(|| {
            member_column(self.fold_sides, pad_top, pad_bottom)
                .when_some(glide_height, |this, height| this.h(px(height)))
                .when(!gliding, |this| this.gap(px(gap)))
                .children(shown_members.into_iter().zip(shares).map(|(m, share)| {
                    if !gliding {
                        return m.element;
                    }
                    let slot = div().flex_none().h(px(pitch(&m, share)));
                    if m.kept {
                        slot.child(m.element).into_any_element()
                    } else if share <= 0.0 {
                        slot.into_any_element()
                    } else {
                        slot.child(
                            div()
                                .h(px(snap_to_device(m.height * share, device)))
                                .opacity(share)
                                .overflow_hidden()
                                .child(m.element),
                        )
                        .into_any_element()
                    }
                }))
        });
        let fold = fold.map(|fold| {
            if moving && !folding {
                div()
                    .flex_none()
                    .h(px(total.min(reach) * open))
                    .opacity(open)
                    .overflow_hidden()
                    .child(fold)
                    .into_any_element()
            } else {
                fold.into_any_element()
            }
        });
        let id = self.id.clone();
        let ancestors = self.ancestors.clone();
        let redraw = crate::window::panes::redraw_part();
        let (fill, stroke) = (self.fill, self.stroke);
        group_frame(row_id("group-block", self.id.as_str()), self.pad_y)
            .drag_over::<TabDrag>(move |style, _, _, _| style.bg(fill).border_color(stroke))
            .on_hover(crate::sidebar::scroll_hold::held_hover(
                self.window_key.clone(),
                format!("group-block:{}", self.id),
                move |hovered, window, cx| {
                    group_ui(window, cx).set_hovered(&id, ancestors.clone(), *hovered);
                    redraw.run(window, cx);
                },
            ))
            .when(opacity > 0.0, |this| {
                this.child(group_box(fill, stroke, opacity))
            })
            .children(self.active_indicator)
            .child(self.header)
            .children(fold)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_title_measurer_paints_nothing_so_a_colour_emoji_is_drawn_once() {
        let mut measurer = title_measurer("🐜 Ants".into(), 13.0, 18.0);
        assert_eq!(
            gpui::Styled::style(&mut measurer).visibility,
            Some(gpui::Visibility::Hidden),
            "colour emoji ignore the transparent text colour, so the measuring copy has to be hidden"
        );
    }
    use super::*;

    #[test]
    fn coloured_groups_carry_a_tint_at_rest() {
        let neutral = (Hsla::white().opacity(0.1), Hsla::white().opacity(0.1));
        let (fill, stroke, rest) = group_surface(Some(GroupColor::Blue), neutral);
        assert!(rest);
        assert!((fill.a - 0.16).abs() < 1e-4 && (stroke.a - 0.3).abs() < 1e-4);
        let (fill, _, rest) = group_surface(None, neutral);
        assert!(!rest);
        assert_eq!(fill, neutral.0);
        let (fill, stroke, rest) = group_surface(Some(GroupColor::NoColor), neutral);
        assert!(!rest && fill.a == 0.0 && stroke.a == 0.0);
        assert_eq!(group_tint(Some(GroupColor::NoColor)), None);
    }

    #[test]
    fn the_meeting_wiggle_swings_through_its_keyframes() {
        assert_eq!(wiggle_value(0.0), Some(0.0));
        assert_eq!(wiggle_value(100.0), Some(-1.0 + 2.0));
        assert!((wiggle_value(150.0).expect("mid") - 0.0).abs() < 1e-5);
        assert_eq!(wiggle_value(500.0), Some(0.3));
        assert_eq!(wiggle_value(600.0), None);
    }

    #[test]
    fn own_icons_skip_the_placeholder_symbol() {
        assert!(has_own_icon(Some("🚀")));
        assert!(!has_own_icon(Some(NO_GROUP_ICON)));
        assert!(!has_own_icon(Some("")));
        assert!(!has_own_icon(None));
    }
}

#[cfg(test)]
mod ui_tests {
    use std::time::Duration;

    use ardia_state::{Action, GroupPatch};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use crate::tests::support::Browser;

    fn grouped(cx: &mut TestAppContext) -> (Browser, ardia_state::GroupId) {
        let browser = Browser::open(cx);
        let a = browser.new_tab(cx, "https://a.test/");
        let b = browser.new_tab(cx, "https://b.test/");
        browser.act(
            cx,
            Action::CreateGroup {
                tabs: vec![a, b],
                name: "Reading".into(),
            },
        );
        let group = browser
            .state()
            .groups
            .keys()
            .next()
            .cloned()
            .expect("a group");
        (browser, group)
    }

    fn collapse(browser: &Browser, cx: &mut TestAppContext, group: &ardia_state::GroupId) {
        browser.act(
            cx,
            Action::UpdateGroup {
                group: group.clone(),
                patch: GroupPatch {
                    collapsed: Some(true),
                    ..GroupPatch::default()
                },
            },
        );
    }

    #[gpui::test]
    fn clicking_a_group_header_folds_it(cx: &mut TestAppContext) {
        let (browser, group) = grouped(cx);
        browser.click(cx, "group-header");
        assert!(browser.state().groups[&group].collapsed);
        browser.click(cx, "group-header");
        assert!(!browser.state().groups[&group].collapsed);
    }

    fn group_folder_target(group: &ardia_state::GroupId) -> f32 {
        super::folder_art::FOLDER_TARGETS.with(|drawn| {
            let drawn = drawn.borrow();
            let (_, target) = drawn
                .iter()
                .find(|(key, _)| key.contains("group-folder") && key.contains(group.as_str()))
                .expect("the group's folder was drawn");
            *target
        })
    }

    #[gpui::test]
    fn a_folded_group_still_showing_a_tab_keeps_its_folder_ajar(cx: &mut TestAppContext) {
        let (browser, group) = grouped(cx);
        let tab = browser.state().groups[&group].tab_ids[0].clone();
        let other = browser.new_tab(cx, "https://c.test/");
        browser.act(cx, Action::ActivateTab { tab: other });
        collapse(&browser, cx, &group);
        browser.redraw(cx);
        assert_eq!(group_folder_target(&group), 0.0, "nothing is shown");
        browser.act(cx, Action::ActivateTab { tab });
        browser.redraw(cx);
        assert_eq!(
            group_folder_target(&group),
            super::folder_art::FOLDER_AJAR,
            "the focused tab is still listed"
        );
        let other = browser.new_tab(cx, "https://d.test/");
        browser.act(cx, Action::ActivateTab { tab: other });
        browser.redraw(cx);
        assert_eq!(
            group_folder_target(&group),
            super::folder_art::FOLDER_AJAR,
            "the tab stays listed after the page moves on"
        );
        browser.click(cx, "group-header");
        browser.redraw(cx);
        assert_eq!(
            group_folder_target(&group),
            0.0,
            "hiding it closes the folder"
        );
    }

    #[gpui::test]
    fn resting_on_a_folded_group_opens_its_tab_panel(cx: &mut TestAppContext) {
        let (browser, group) = grouped(cx);
        let other = browser.new_tab(cx, "https://c.test/");
        browser.act(cx, Action::ActivateTab { tab: other });
        collapse(&browser, cx, &group);
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        std::thread::sleep(Duration::from_millis(
            crate::sidebar::list_motion::SLIDE_MS + 60,
        ));
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        let header = browser.bounds(cx, "group-header").expect("the header");
        visual.simulate_mouse_move(header.center(), None, Modifiers::none());
        visual.executor().advance_clock(Duration::from_millis(
            ardia_theme::motion::HOVER_CARD_DELAY_MS + 100,
        ));
        visual.run_until_parked();
        assert!(visual.debug_bounds("group-panel").is_some());
    }

    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    #[gpui::test]
    fn a_shown_group_panel_keeps_its_body_while_other_panels_are_built(cx: &mut TestAppContext) {
        let (browser, group) = grouped(cx);
        let other = browser.new_tab(cx, "https://c.test/");
        browser.act(cx, Action::ActivateTab { tab: other });
        collapse(&browser, cx, &group);
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        std::thread::sleep(Duration::from_millis(
            crate::sidebar::list_motion::SLIDE_MS + 60,
        ));
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        let header = browser.bounds(cx, "group-header").expect("the header");
        visual.simulate_mouse_move(header.center(), None, Modifiers::none());
        visual.executor().advance_clock(Duration::from_millis(
            ardia_theme::motion::HOVER_CARD_DELAY_MS + 100,
        ));
        visual.run_until_parked();
        assert!(visual.debug_bounds("group-panel").is_some());
        for n in 0..=crate::sidebar::group_list::KEPT_GROUP_PANELS {
            let view =
                visual.update(|_, cx| gpui::AnyView::from(gpui::AppContext::new(cx, |_| Blank)));
            crate::sidebar::group_list::remember_group_panel(
                "elsewhere",
                ardia_state::TabId::new(format!("group-panel:elsewhere-{n}")),
                view,
                None,
            );
        }
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        assert!(
            visual.debug_bounds("group-panel").is_some(),
            "the shown card keeps its body"
        );
    }

    #[test]
    fn shared_folder_marks_use_the_old_symbols_and_frame() {
        assert_eq!(
            crate::sidebar::group_list::SharedMark::Shared.symbol(),
            "person.2.fill"
        );
        assert_eq!(
            crate::sidebar::group_list::SharedMark::Waiting.symbol(),
            "icloud.and.arrow.down"
        );
        assert_eq!(
            crate::sidebar::group_list::SharedMark::Error.symbol(),
            "exclamationmark.icloud"
        );
        assert_eq!(crate::sidebar::group_list::SHARED_MARK_FRAME, (16.0, 10.0));
        assert_eq!(crate::sidebar::group_list::SHARED_MARK_POINTS, 10.0);
    }
}
