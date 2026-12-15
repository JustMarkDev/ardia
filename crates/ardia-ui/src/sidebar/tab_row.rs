use std::sync::Arc;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::TabId;
use ardia_state::model::TabPin;
use ardia_state::splits::SplitView;
use ardia_state::tabs::Tab;
use ardia_state::unread::{tab_unread, title_without_unread};
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, ElementId, FontWeight, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Pixels, SharedString, div, prelude::*,
};

use crate::msg::{MenuTarget, Msg, RenameTarget};
use crate::primitives::controls::{IconButton, spinner, tooltip};
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::primitives::hairline::gradient_hairline;
use crate::primitives::hover_fill::pressed_scale;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::outer_glow::outer_glow;
use crate::primitives::unread::unread_count;
use crate::sidebar::away_title;
use crate::sidebar::drag::{self, DragKind, DropContext, DropSpot, Ghost, RowTarget};
use crate::sidebar::drag_motion;
use crate::sidebar::hover_card;
use crate::sidebar::list_motion;
use crate::sidebar::row_look::{self, RowFill};
use crate::window::chrome::{Chrome, TabDrag, tab_title};

pub const ROW_GROUP: &str = "tab-row";
pub const TITLE_GAP: f32 = 7.0;
pub const STATUS_GAP: f32 = 6.0;
pub const STATUS_GLYPH_FRAME: (f32, f32) = (18.0, 16.0);

thread_local! {
    static ROWS_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn rows_built() -> u64 {
    ROWS_BUILT.with(std::cell::Cell::get)
}

fn note_row_built() {
    ROWS_BUILT.with(|built| built.set(built.get() + 1));
}

pub(super) fn row_key(prefix: &'static str, id: &str) -> SharedString {
    use crate::primitives::symbol_glyphs::KeyedCache;
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static KEYS: RefCell<HashMap<&'static str, KeyedCache<String, SharedString>>> = RefCell::new(HashMap::new());
    }
    KEYS.with_borrow_mut(|keys| {
        let names = keys.entry(prefix).or_insert_with(|| KeyedCache::new(256));
        if let Some(key) = names.get(id) {
            return key;
        }
        let key = SharedString::from(format!("{prefix}:{id}"));
        names.insert(id.to_owned(), key.clone());
        key
    })
}

pub fn row_id(prefix: &'static str, id: &str) -> ElementId {
    ElementId::Name(row_key(prefix, id))
}

pub fn row_shell(
    id: ElementId,
    c: &Chrome,
    selected: bool,
    secondary: bool,
    indent: f32,
) -> gpui::Stateful<gpui::Div> {
    row_base(id, c, selected, secondary, indent, true)
}

fn painted(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    fill: RowFill,
    hoverable: bool,
) -> gpui::Stateful<gpui::Div> {
    let glow = if fill.glow {
        row_look::selected_glow(c)
    } else {
        Vec::new()
    };
    paint_row(row, fill, glow, hoverable, None)
}

pub fn frame_pump() -> AnyElement {
    gpui::canvas(
        |_, window, _| window.request_animation_frame(),
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

pub(crate) fn paint_row(
    row: gpui::Stateful<gpui::Div>,
    fill: RowFill,
    glow: Vec<gpui::BoxShadow>,
    hoverable: bool,
    fade: Option<f32>,
) -> gpui::Stateful<gpui::Div> {
    let faded_hover = match (fade, fill.hover, hoverable) {
        (Some(level), Some(hover), true) if level > 0.0 => Some(hover.opacity(level)),
        _ => None,
    };
    row.when_some(fill.rest.or(faded_hover), |this, color| this.bg(color))
        .when_some(fill.border, |this, hairline| {
            this.child(row_hairline(hairline))
        })
        .when(!glow.is_empty(), |this| {
            this.child(outer_glow(px(row_look::chrome_radius()), glow))
        })
        .when(hoverable, |this| {
            this.when_some(fill.hover.filter(|_| fade.is_none()), |this, hover| {
                this.hover(move |style| style.bg(hover))
            })
            .when_some(fill.pressed, |this, pressed| {
                this.active(move |style| style.bg(pressed))
            })
        })
}

pub fn row_hairline(hairline: row_look::Hairline) -> AnyElement {
    if hairline.top == hairline.bottom {
        return selection_hairline(hairline.top, hairline.width).into_any_element();
    }
    gradient_hairline(
        hairline.top,
        hairline.bottom,
        px(hairline.width),
        px(row_look::chrome_radius()),
    )
}

pub fn selection_hairline(color: gpui::Hsla, width: f32) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(row_look::chrome_radius()))
        .border(px(width))
        .border_color(color)
}

pub fn row_base(
    id: ElementId,
    c: &Chrome,
    selected: bool,
    secondary: bool,
    indent: f32,
    hoverable: bool,
) -> gpui::Stateful<gpui::Div> {
    painted(
        row_frame(id, indent),
        c,
        row_look::row_fill(c, selected, secondary && !selected),
        hoverable,
    )
}

pub(crate) fn row_frame(id: ElementId, indent: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group(ROW_GROUP)
        .relative()
        .flex_none()
        .h(px(sidebar::row_height()))
        .pl(px(sidebar::ROW_CONTENT_LEFT + indent))
        .pr(px(sidebar::ROW_TRAILING))
        .rounded(px(row_look::chrome_radius()))
        .flex()
        .items_center()
        .gap(px(TITLE_GAP))
}

pub(crate) fn row_title_label(
    title: SharedString,
    ink: gpui::Hsla,
    look: &crate::look::Look,
    quiet: bool,
) -> AnyElement {
    fade_label(title, ink, row_look::title_size_for(look, quiet))
        .weight(FontWeight::NORMAL)
        .line_height(row_look::title_line_height_for(look, quiet))
        .into_any_element()
}

pub fn holds_selection(c: &Chrome, tab: &TabId) -> bool {
    let selection = &c.window.chrome.selection;
    selection.len() > 1 && selection.contains(tab)
}

pub(crate) fn shows_another_split(c: &Chrome, tab: &TabId) -> bool {
    c.active
        .and_then(|active| c.state.split_of(active.id.as_str()))
        .is_some_and(|split| !split.contains(tab.as_str()))
}

pub(crate) fn plain_press(event: &MouseDownEvent, clicks: usize) -> bool {
    let m = event.modifiers;
    clicks < 2 && !m.platform && !m.control && !m.shift && !m.alt
}

pub(crate) fn tab_press_target(tab: &TabId) -> String {
    format!("tab-clicks:{}", tab.as_str())
}

pub(crate) fn pick_on_click(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    move |event, window, cx| {
        if let gpui::ClickEvent::Mouse(click) = event
            && !plain_press(
                &click.down,
                crate::click_chain::click(&tab_press_target(&id), event, window),
            )
        {
            return;
        }
        emit.send(
            Msg::PickTab {
                tab: id.clone(),
                toggle: false,
                range: false,
            },
            window,
            cx,
        );
    }
}

fn pick(
    c: &Chrome,
    tab: &Tab,
    defer_pick: bool,
) -> impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    let key = c.window.id.as_str().to_owned();
    let was_active = c.is_active(&tab.id);
    move |event, window, cx| {
        hover_card::dismiss(&key, window, cx);
        let clicks = crate::click_chain::down(&tab_press_target(&id), event, window);
        let deferred = defer_pick && plain_press(event, clicks);
        let toggle = event.modifiers.platform || event.modifiers.control;
        crate::press_telemetry::note_press_started(
            id.as_str(),
            !deferred && clicks < 2 && !toggle && !event.modifiers.shift && !was_active,
            window.is_window_active(),
        );
        if deferred {
            return;
        }
        if clicks == 2 {
            emit.send(Msg::Rename(Some(RenameTarget::Tab(id.clone()))), window, cx);
            return;
        }
        if event.modifiers.alt
            && event.modifiers.shift
            && !crate::keybindings::primary_held(&event.modifiers)
        {
            emit.send(Msg::PickTabIntoGroup(id.clone()), window, cx);
            return;
        }
        emit.send(
            Msg::PickTab {
                tab: id.clone(),
                toggle,
                range: event.modifiers.shift,
            },
            window,
            cx,
        );
    }
}

fn menu(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    let key = c.window.id.as_str().to_owned();
    move |event, window, cx| {
        cx.stop_propagation();
        hover_card::dismiss(&key, window, cx);
        emit.send(
            Msg::Menu(Some((MenuTarget::Tab(id.clone()), event.position))),
            window,
            cx,
        );
    }
}

fn middle_press(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    move |_, window, cx| emit.send(Msg::MiddlePressTab(id.clone()), window, cx)
}

fn middle_release(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&gpui::MouseUpEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    move |_, window, cx| {
        emit.send(
            Msg::MiddleReleaseTab {
                tab: id.clone(),
                direct_close: false,
            },
            window,
            cx,
        )
    }
}

fn middle_cancel(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&gpui::MouseUpEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    move |_, window, cx| emit.send(Msg::MiddleCancelTab(id.clone()), window, cx)
}

pub fn drag_payload(c: &Chrome, tab: &Tab) -> TabDrag {
    drag_payload_with(
        c,
        tab,
        c.tile_favicon(tab),
        row_look::container_mark(c.state, tab),
    )
}

pub(super) fn drag_payload_with(
    c: &Chrome,
    tab: &Tab,
    favicon: Favicon,
    container: Option<row_look::ContainerMark>,
) -> TabDrag {
    TabDrag {
        tab: tab.id.clone(),
        title: tab_title(tab),
        favicon,
        p: *c.p,
        whole: None,
        container,
    }
}

pub fn shown_title(c: &Chrome, tab: &Tab) -> String {
    let title = crate::window::chrome::display_title(tab);
    if tab.custom_title.as_deref().is_some_and(|t| !t.is_empty()) {
        return title;
    }
    let unread = tab_unread(&c.state.settings, tab);
    title_without_unread(&title, unread.as_ref()).to_owned()
}

pub fn title_element(c: &Chrome, tab: &Tab, active: bool) -> AnyElement {
    let hovered = row_look::is_hovered(c.window.id.as_str(), tab.id.as_str());
    title_element_with(
        c,
        tab,
        active,
        SharedString::from(shown_title(c, tab)),
        row_look::shown_marks(c.state, tab, active, hovered),
    )
}

fn title_element_with(
    c: &Chrome,
    tab: &Tab,
    active: bool,
    title: SharedString,
    marks: row_look::RowMarks,
) -> AnyElement {
    if c.renaming_tab(&tab.id) {
        return div()
            .flex_1()
            .min_w_0()
            .debug_selector(|| "rename-input".into())
            .child(c.rename_input.clone())
            .into_any_element();
    }
    let color = row_look::title_color(c, active);
    let size = row_look::title_size(c);
    let height = row_look::title_line_height_for(c.look, row_look::quiet(c));
    let resettable = !matches!(&tab.pin, Some(pin) if pin.is_tile());
    if let Some(away) = resettable
        .then(|| away_title::row_away_title(tab))
        .flatten()
    {
        return away_title::away_label(
            &away,
            away_title::AwayLabel {
                color,
                size,
                weight: FontWeight::NORMAL,
                height,
                dim_title: marks.dim_title,
                max_width: (c.layout.sidebar_width
                    - 2.0 * sidebar::INSET
                    - sidebar::ROW_CONTENT_LEFT
                    - sidebar::ROW_TRAILING
                    - row_look::icon_size(c)
                    - TITLE_GAP)
                    .max(0.0),
            },
        );
    }
    row_title_label(title, marks.title_ink(color), c.look, row_look::quiet(c))
}

fn icon_slot(
    c: &Chrome,
    tab: &Tab,
    active: bool,
    favicon: &Favicon,
    marks: row_look::RowMarks,
    lift: ardia_theme::FaviconLift,
) -> AnyElement {
    let slot = row_key("tab-icon", tab.id.as_str());
    let size = row_look::icon_size(c);
    div()
        .debug_selector(move || slot.to_string())
        .flex_none()
        .relative()
        .child(crate::media::tab_badges::with_badges(
            c,
            tab,
            size,
            div()
                .flex_none()
                .relative()
                .child(icon_face(c, tab, active, favicon, marks, lift))
                .children(crate::content::peek_overlay::peek_mark(c, &tab.id, size))
                .into_any_element(),
        ))
        .into_any_element()
}

fn icon_face(
    c: &Chrome,
    tab: &Tab,
    active: bool,
    favicon: &Favicon,
    marks: row_look::RowMarks,
    lift: ardia_theme::FaviconLift,
) -> AnyElement {
    let size = row_look::icon_size(c);
    let favicon = div()
        .flex_none()
        .relative()
        .when(marks.icon_dimmed(), |this| {
            this.opacity(marks.icon_opacity(&lift))
        })
        .children(row_look::favicon_chip(&lift, size))
        .child(render_favicon(favicon, size, c.p))
        .children(row_look::engine_mark(c, tab, size));
    let resettable =
        !matches!(&tab.pin, Some(pin) if pin.is_tile()) && hover_card::away_from_pin(tab);
    if !resettable {
        return favicon.into_any_element();
    }
    let ink = if active {
        c.p.text_selected
    } else {
        c.p.text_tab
    };
    let group = row_key("reset", tab.id.as_str());
    let tip = match crate::keybindings::hint(c.state, "returnToPinnedUrl") {
        Some(keys) => format!("Back to Pinned URL {keys}"),
        None => "Back to Pinned URL".to_owned(),
    };
    div()
        .id(group.clone())
        .a11y_button("Back to Pinned URL")
        .group(group.clone())
        .flex_none()
        .relative()
        .size(px(size))
        .tooltip(tooltip(tip.into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(
            c.emit
                .click(Msg::Store(ardia_state::Action::ReturnToPinnedUrl {
                    tab: tab.id.clone(),
                })),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .group_hover(group.clone(), |style| style.opacity(0.))
                .child(favicon),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.))
                .child(icon(Icon::Undo, c.points(11.), ink)),
        )
        .into_any_element()
}

fn pip_button(c: &Chrome, tab: &Tab) -> Option<AnyElement> {
    let open = c.host.media_pip_open(&tab.id);
    let frame = crate::sidebar::tab_badge_motion::pip(c.window.id.as_str(), &tab.id, open);
    if !frame.visible() {
        return None;
    }
    let (w, h) = STATUS_GLYPH_FRAME;
    let host = std::sync::Arc::clone(c.host);
    let id = tab.id.clone();
    Some(
        div()
            .id(row_id("pip", tab.id.as_str()))
            .a11y_button("Exit Picture in Picture")
            .flex_none()
            .ml(px(-TITLE_GAP + STATUS_GAP * frame.presence))
            .w(px(c.points(w) * frame.presence))
            .h(px(c.look.icon_points(h)))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when(open, |this| {
                this.tooltip(tooltip("Exit Picture in Picture".into(), c.p))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, _| {
                        host.send(crate::HostCommand::ToggleMediaPip(id.clone()))
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(frame.presence)
                    .scale(frame.scale())
                    .child(icon(Icon::PictureInPicture, c.points(12.), c.p.text_tab)),
            )
            .when(frame.moving, |this| this.child(frame_pump()))
            .into_any_element(),
    )
}

pub fn toggle_mute_press(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let msg = Msg::Stores(ardia_state::mute::toggle_mute(c.state, tab));
    move |_, window, cx| {
        cx.stop_propagation();
        emit.send(msg.clone(), window, cx);
    }
}

pub struct SpeakerBadge {
    pub id: &'static str,
    pub size: (f32, f32),
    pub radius: f32,
    pub backing: Option<gpui::Hsla>,
}

pub fn speaker_badge(
    c: &Chrome,
    tab: &Tab,
    badge: SpeakerBadge,
    glyph: AnyElement,
) -> gpui::Stateful<gpui::Div> {
    let title = ardia_state::mute::mute_title(ardia_state::mute::mute_state(c.state, tab));
    let selector = row_key(badge.id, tab.id.as_str());
    let (w, h) = badge.size;
    div()
        .id(selector.clone())
        .a11y_button(title)
        .debug_selector(move || selector.to_string())
        .w(px(w))
        .h(px(h))
        .rounded(px(badge.radius))
        .when_some(badge.backing, |this, fill| this.bg(fill))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tooltip(title.into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(toggle_mute_press(c, tab))
        .child(
            div()
                .id("fill")
                .absolute()
                .inset_0()
                .rounded(px(badge.radius))
                .hover(|s| s.bg(c.p.toolbar_hover))
                .active(|s| s.bg(c.p.toolbar_pressed)),
        )
        .child(glyph)
}

pub fn animated_speaker_glyph(
    frame: crate::sidebar::tab_badge_motion::SpeakerFrame,
    size: f32,
    color: gpui::Hsla,
) -> AnyElement {
    let incoming = if frame.muted {
        Icon::SpeakerSlash
    } else {
        Icon::Speaker
    };
    let outgoing = if frame.muted {
        Icon::Speaker
    } else {
        Icon::SpeakerSlash
    };
    div()
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .when(frame.swap < 0.999, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(1.0 - frame.swap)
                    .scale(frame.outgoing_scale())
                    .child(icon(outgoing, size, color)),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .opacity(frame.swap)
                .scale(frame.incoming_scale())
                .child(icon(incoming, size, color)),
        )
        .into_any_element()
}

fn speaker(c: &Chrome, tab: &Tab) -> Option<AnyElement> {
    let mute = ardia_state::mute::mute_state(c.state, tab);
    let shown = tab.live.audible || mute.is_some();
    let frame = crate::sidebar::tab_badge_motion::speaker(
        c.window.id.as_str(),
        &tab.id,
        shown,
        mute.is_some(),
    );
    if !frame.visible() {
        return None;
    }
    let (w, h) = STATUS_GLYPH_FRAME;
    let slot_w = c.points(w);
    let slot_h = c.look.icon_points(h);
    let glyph = animated_speaker_glyph(frame, c.points(12.), c.p.text_tab);
    let content = if shown {
        speaker_badge(
            c,
            tab,
            SpeakerBadge {
                id: "row-mute",
                size: (slot_w, slot_h),
                radius: row_look::close_radius(),
                backing: None,
            },
            glyph,
        )
        .relative()
        .flex_none()
        .opacity(frame.presence)
        .scale(frame.scale())
        .active(|s| pressed_scale(s, crate::primitives::tokens::press_scale::ICON))
        .into_any_element()
    } else {
        div()
            .flex_none()
            .w(px(slot_w))
            .h(px(slot_h))
            .flex()
            .items_center()
            .justify_center()
            .opacity(frame.presence)
            .scale(frame.scale())
            .child(glyph)
            .into_any_element()
    };
    Some(
        div()
            .flex_none()
            .ml(px(-TITLE_GAP + STATUS_GAP * frame.presence))
            .w(px(slot_w * frame.presence))
            .h(px(slot_h))
            .when(!shown, |this| this.overflow_hidden())
            .flex()
            .items_center()
            .justify_center()
            .child(content)
            .when(frame.moving, |this| this.child(frame_pump()))
            .into_any_element(),
    )
}

pub struct CloseControl {
    pub glyph: Icon,
    pub tooltip: String,
}

pub fn close_control(c: &Chrome, tab: &Tab) -> CloseControl {
    let shortcut = |title: &str| match crate::keybindings::hint(c.state, "closeTab") {
        Some(keys) => format!("{title} {keys}"),
        None => title.to_owned(),
    };
    if !c.state.in_pinned_container(tab.id.as_str()) {
        return CloseControl {
            glyph: Icon::XMark,
            tooltip: shortcut("Close Tab"),
        };
    }
    if !tab.page.has_page() {
        CloseControl {
            glyph: Icon::XMark,
            tooltip: "Remove Pinned Tab".to_owned(),
        }
    } else {
        CloseControl {
            glyph: Icon::Minus,
            tooltip: shortcut("Unload Tab"),
        }
    }
}

pub fn close_button(c: &Chrome, tab: &Tab) -> IconButton {
    let control = close_control(c, tab);
    IconButton::new(row_id("close", tab.id.as_str()), control.glyph, c.p)
        .glyph(row_look::CLOSE_GLYPH)
        .square(row_look::CLOSE_BOX, row_look::close_radius())
        .centres_ink()
        .color(c.p.icon)
        .fills(c.p.toolbar_hover, c.p.toolbar_pressed)
        .tooltip(control.tooltip, c.p)
        .on_click(c.emit.click(Msg::PressTabClose(tab.id.clone())))
}

fn close_slot(c: &Chrome, tab: &Tab, active: bool, renaming: bool, hovered: bool) -> AnyElement {
    let loading = tab.live.loading;
    let loading_frame =
        crate::sidebar::tab_badge_motion::loading(c.window.id.as_str(), &tab.id, loading);
    let active_unread = tab_unread(&c.state.settings, tab);
    let unread_frame =
        crate::sidebar::tab_badge_motion::unread(c.window.id.as_str(), &tab.id, active_unread);
    let ink = if active {
        c.p.text_selected
    } else {
        c.p.text_tab
    };
    let status = loading_frame.visible() || unread_frame.visible();
    div()
        .flex_none()
        .relative()
        .self_stretch()
        .flex()
        .items_center()
        .justify_end()
        .when(!renaming && hovered, |this| {
            this.min_w(px(row_look::CLOSE_BOX))
        })
        .when(status, |this| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .when(!renaming, |d| {
                        d.group_hover(ROW_GROUP, |style| style.opacity(0.))
                    })
                    .when(loading_frame.visible(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .w(px(sidebar::SPINNER_SIZE * loading_frame.presence))
                                .h(px(sidebar::SPINNER_SIZE))
                                .mr(px(row_look::SPACE_XXS * loading_frame.presence))
                                .flex()
                                .items_center()
                                .justify_end()
                                .child(
                                    div()
                                        .flex_none()
                                        .opacity(loading_frame.presence)
                                        .scale(loading_frame.scale())
                                        .child(spinner(sidebar::SPINNER_SIZE, c.p.text_secondary)),
                                ),
                        )
                    })
                    .when_some(
                        unread_frame
                            .visible()
                            .then_some(unread_frame.unread.as_ref())
                            .flatten(),
                        |d, unread| {
                            let width = crate::primitives::unread::row_unread_width(unread);
                            d.child(
                                div()
                                    .flex_none()
                                    .ml(px(crate::primitives::unread::UNREAD_INLINE_GAP
                                        * unread_frame.presence))
                                    .when(unread_frame.moving, |slot| {
                                        slot.min_w_0().max_w(px(width * unread_frame.presence))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .child(
                                        div()
                                            .flex_none()
                                            .opacity(unread_frame.presence)
                                            .scale(unread_frame.scale())
                                            .child(unread_count(unread, Some(ink), c.p.dark)),
                                    ),
                            )
                        },
                    )
                    .when(loading_frame.moving || unread_frame.moving, |d| {
                        d.child(frame_pump())
                    }),
            )
        })
        .when(!renaming && hovered, |this| {
            this.child(
                div()
                    .debug_selector(|| "row-close".into())
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .opacity(0.)
                    .group_hover(ROW_GROUP, |style| style.opacity(1.))
                    .items_center()
                    .child(close_button(c, tab)),
            )
        })
        .into_any_element()
}

crate::window::forget::window_state! {
    static NEW_TAB_FLOORS: std::collections::HashMap<String, gpui::Pixels>;
}

fn attach_row_drag_with(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    tab: &Arc<Tab>,
    drops: &DropContext,
    payload: TabDrag,
) -> gpui::Stateful<gpui::Div> {
    let source = c.drag_source();
    let tab = Arc::clone(tab);
    let tile = sidebar::pinned_tile_height() * 1.5;
    let key = c.window.id.as_str().to_owned();
    let press_key = key.clone();
    let begin_drops = drops.clone();
    let id = tab.id.clone();
    row.on_mouse_down(MouseButton::Left, move |event, _, _| {
        drag::note_press(&press_key, event.position)
    })
    .on_drag(payload, move |_, grab, window, cx| {
        let props = source.snapshot();
        let c = props.chrome().ink();
        let mut ghost = Ghost::new(&c, &tab, DragKind::Row, drag::row_ghost_width(&c), tile);
        drag::begin(&key, &id, DragKind::Row, &begin_drops, grab, &ghost);
        hover_card::dismiss(&key, window, cx);
        window.refresh();
        ghost.count = begin_drops.moving_with(&id).len().max(1);
        ghost.card = ghost.card.snapped(window);
        cx.new(|_| ghost.view())
    })
    .on_drop({
        let drops = drops.clone();
        move |drag: &TabDrag, window, cx| drops.drop(drag, window, cx)
    })
}

pub fn row_wrapper(c: &Chrome, tab: &Tab, row: AnyElement) -> AnyElement {
    keyed_row_wrapper(c, &tab.id, tab, RowTarget::new(c, tab), row)
}

fn keyed_row_wrapper(
    c: &Chrome,
    key: &TabId,
    tab: &Tab,
    target: RowTarget,
    row: AnyElement,
) -> AnyElement {
    let pitch = f32::from(px(sidebar::row_pitch()));
    let room = drag_motion::row_room(c.window.id.as_str(), key).unwrap_or_else(|| {
        let (above, below) = drag::row_gaps(c, key);
        drag_motion::incoming_room(
            c.window.id.as_str(),
            key,
            if above { pitch } else { 0.0 },
            if below { pitch } else { 0.0 },
            motion_clock::now(),
        )
    });
    let collapse = room.hidden.then(|| room.collapse.unwrap_or(0.0));
    let drops = DropContext::new(c);
    let ghosts = (key == &tab.id && drops.first_row() == Some(&tab.id))
        .then(|| list_motion::ghosts_under(c.window.id.as_str(), &tab.id))
        .flatten();
    div()
        .id(row_id("tabwrap", key.as_str()))
        .flex_none()
        .flex()
        .flex_col()
        .when_some(collapse, |this, size| {
            this.h(Pixels::from(size))
                .mb(Pixels::from(
                    -(pitch - f32::from(px(sidebar::row_height()))),
                ))
                .overflow_hidden()
                .opacity(0.)
        })
        .when(room.moving, |this| this.child(frame_pump()))
        .on_drag_move::<TabDrag>(move |event, window, cx| target.moved(event, window, cx))
        .on_drop(move |drag: &TabDrag, window, cx| drops.drop(drag, window, cx))
        .on_drop({
            let emit = c.emit.clone();
            let window_id = c.window.id.clone();
            let shown = c.state.windows.get(&c.window.id).cloned();
            let row = tab.id.clone();
            move |paths: &gpui::ExternalPaths, window, cx| {
                let index = shown
                    .as_ref()
                    .and_then(|w| w.tab_ids.iter().position(|t| t == &row));
                if let Some(msg) = drag::file_drop(&window_id, index, paths) {
                    emit.send(msg, window, cx);
                }
            }
        })
        .on_drag_move::<gpui::ExternalItems>({
            let key = c.window.id.as_str().to_owned();
            let target = tab.id.clone();
            move |event, window, _| {
                drag::external_moved(
                    &key,
                    event.bounds,
                    event.event.position,
                    Some(&target),
                    window,
                )
            }
        })
        .on_drop({
            let emit = c.emit.clone();
            let window_id = c.window.id.clone();
            let shown = c.state.windows.get(&c.window.id).cloned();
            let row = tab.id.clone();
            let pinned_row = tab.pin.as_ref().is_some_and(TabPin::is_row);
            move |items: &gpui::ExternalItems, window, cx| {
                let index = shown.as_ref().and_then(|w| {
                    drag::external_index(window_id.as_str(), &w.tab_ids)
                        .or_else(|| w.tab_ids.iter().position(|t| t == &row))
                });
                let msg = if pinned_row {
                    drag::pinned_items_drop(&window_id, index, items, TabPin::Row)
                } else {
                    drag::items_drop(&window_id, index, items)
                };
                if let Some(msg) = msg {
                    emit.send(msg, window, cx);
                }
                window.refresh();
            }
        })
        .when(room.above > 0.0, |this| {
            this.child(drag::gap_of(room.above))
        })
        .child(list_motion::revealing(
            c.window.id.as_str(),
            key,
            list_motion::sliding(
                c.window.id.as_str(),
                key,
                &list_motion::origin_key(
                    tab.profile_id.as_str(),
                    c.state
                        .sidebar_group_of(tab.id.as_str())
                        .map(|g| g.id.as_str()),
                ),
                !crate::sidebar::pager::paging(c.window.id.as_str()),
                div()
                    .id(row_id("tabslide", key.as_str()))
                    .relative()
                    .children(ghosts)
                    .child(row)
                    .when_some(
                        list_motion::appearing(c.window.id.as_str(), key),
                        |this, shown| this.opacity(shown).child(frame_pump()),
                    )
                    .into_any_element(),
            )
            .into_any_element(),
        ))
        .when(room.below > 0.0, |this| {
            this.child(drag::gap_of(room.below))
        })
        .into_any_element()
}

pub fn list_in_motion(c: &Chrome) -> bool {
    let window = c.window.id.as_str();
    drag::live_drag(window).is_some()
        || drag_motion::busy(window)
        || crate::sidebar::strip_drag::incoming(&c.window.id, &c.state.focus_order).is_some()
        || crate::sidebar::pager::paging(window)
}

pub fn row_in_motion(c: &Chrome, key: &TabId) -> bool {
    let window = c.window.id.as_str();
    let profile = c
        .sections
        .profile
        .as_ref()
        .unwrap_or(&c.window.profile_id)
        .as_str();
    let settled = crate::sidebar::active_indicator::take_vertical_settled(window, profile, key);
    settled
        || list_in_motion(c)
        || crate::sidebar::tab_badge_motion::tab_in_motion(window, key)
        || drag_motion::row_room(window, key).is_some()
        || list_motion::offset(window, key).is_some()
        || list_motion::appearing(window, key).is_some()
}

pub fn tab_row(c: &Chrome, tab: &Arc<Tab>, depth: usize) -> AnyElement {
    note_row_built();
    let active = c.is_active(&tab.id);
    let selected = !active && c.is_selected(&tab.id);
    let renaming = c.renaming_tab(&tab.id);
    let indent = depth as f32 * sidebar::GROUP_INDENT;
    let title = SharedString::from(shown_title(c, tab));
    let favicon = c.favicon(tab);
    let container = row_look::container_mark(c.state, tab);
    let hovered = row_look::is_hovered(c.window.id.as_str(), tab.id.as_str());
    let marks = row_look::shown_marks(c.state, tab, active, hovered);
    let lift = row_look::favicon_lift(c.look, &favicon);
    list_motion::note_row(
        c.window.id.as_str(),
        &tab.id,
        list_motion::RowSnap {
            title: title.clone(),
            favicon: favicon.clone(),
            indent,
            hovered,
            ink: row_look::title_color(c, false),
            hover: c.p.tab_hover,
            icon_size: row_look::icon_size(c),
            lift,
            title_size: row_look::title_size(c),
            icon_ink: c.p.icon,
            palette: *c.p,
            container,
        },
    );
    let drops = DropContext::new(c);
    let split_half = drag::split_half(c, &tab.id);
    let row = div()
        .id(row_id("tab", tab.id.as_str()))
        .a11y_button(title.clone())
        .aria_selected(active)
        .debug_selector({
            let id = tab.id.clone();
            move || format!("tab-row:{}", id.as_str())
        })
        .group(ROW_GROUP)
        .relative()
        .flex_none()
        .h(px(sidebar::row_height()))
        .when(active, |row| {
            row.child(crate::onboarding::tour::probe(
                c.window.id.clone(),
                crate::onboarding::tour::Anchor::Tabs,
            ))
        })
        .children(crate::sidebar::paint_log::probe(|| {
            crate::sidebar::paint_log::Probe {
                mark: crate::sidebar::paint_log::Mark::Row,
                key: SharedString::from(tab.id.as_str().to_owned()),
                text: title.clone(),
                icon: true,
                active,
                stand_in: drag_motion::row_room(c.window.id.as_str(), &tab.id)
                    .is_some_and(|room| room.hidden),
            }
        }))
        .pl(px(sidebar::ROW_CONTENT_LEFT + indent))
        .pr(px(sidebar::ROW_TRAILING))
        .rounded(px(row_look::chrome_radius()))
        .flex()
        .items_center()
        .gap(px(TITLE_GAP));
    let (fade, fading) = row_look::hover_fade(c.window.id.as_str(), tab.id.as_str());
    let defer_pick =
        c.layout.peek.is_some() || holds_selection(c, &tab.id) || shows_another_split(c, &tab.id);
    let mut fill = row_look::row_fill(c, active, selected);
    if active
        && crate::sidebar::active_indicator::vertical_gliding_to(
            c.window.id.as_str(),
            c.sections
                .profile
                .as_ref()
                .unwrap_or(&c.window.profile_id)
                .as_str(),
            &tab.id,
        )
    {
        fill.rest = None;
        fill.border = None;
        fill.glow = false;
    }
    let glow = if fill.glow {
        row_look::selected_glow(c)
    } else {
        Vec::new()
    };
    let row = paint_row(row, fill, glow, !renaming, Some(fade))
        .when_some(container, |this, mark| {
            this.child(
                row_look::container_wash(mark, row_look::chrome_radius()).debug_selector({
                    let id = tab.id.clone();
                    move || format!("tab-container:{}", id.as_str())
                }),
            )
        })
        .when(fading, |this| this.child(frame_pump()))
        .on_mouse_down(MouseButton::Left, pick(c, tab, defer_pick))
        .on_mouse_up(MouseButton::Left, |_, _, _| {
            crate::press_telemetry::note_press_released()
        })
        .when(defer_pick, |row| row.on_click(pick_on_click(c, tab)))
        .on_mouse_down(MouseButton::Right, menu(c, tab))
        .on_mouse_down(MouseButton::Middle, middle_press(c, tab))
        .on_mouse_up(MouseButton::Middle, middle_release(c, tab))
        .on_mouse_up_out(MouseButton::Middle, middle_cancel(c, tab));
    let payload = drag_payload_with(c, tab, favicon.clone(), container);
    let row = attach_row_drag_with(row, c, tab, &drops, payload);
    let row = row.when(c.host.agent_holds(&tab.id), |row| {
        row.child(agent_row_mark(c, &tab.id))
    });
    let hold = drag::group_hold(c, &tab.id);
    let row = row.when_some(hold, |row, (shown, moving)| {
        row.child(group_drop_ring(c, shown))
            .when(moving, |d| d.child(frame_pump()))
    });
    let row = hover_card::attach(row, c, tab).map(|this| match split_half {
        None => this
            .child(icon_slot(c, tab, active, &favicon, marks, lift))
            .children(pip_button(c, tab))
            .children(speaker(c, tab))
            .child(title_element_with(c, tab, active, title.clone(), marks))
            .child(close_slot(c, tab, active, renaming, hovered)),
        Some(look) => this
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(TITLE_GAP))
                    .opacity(1.0 - look.shown)
                    .child(icon_slot(c, tab, active, &favicon, marks, lift))
                    .children(pip_button(c, tab))
                    .children(speaker(c, tab))
                    .child(title_element_with(c, tab, active, title, marks))
                    .child(close_slot(c, tab, active, renaming, hovered)),
            )
            .child(split_preview(c, tab, look, active))
            .when(look.moving, |d| d.child(frame_pump())),
    });
    row_wrapper(c, tab, row.into_any_element())
}

pub const PANE_INSET: f32 = 4.0;
pub const PANE_GAP: f32 = 4.0;
pub const GROUP_RING_WIDTH: f32 = 1.5;
pub const GROUP_GLYPH: f32 = 13.0;
pub const GROUP_LIFT: (f32, f32, f32) = (0.16, 1.0, 6.0);

fn agent_row_mark(c: &Chrome, tab: &TabId) -> AnyElement {
    agent_mark(c, tab, row_look::chrome_radius())
}

pub(crate) fn agent_mark(c: &Chrome, tab: &TabId, radius: f32) -> AnyElement {
    let id = tab.clone();
    div()
        .absolute()
        .inset_0()
        .debug_selector(move || format!("agent-row:{}", id.as_str()))
        .rounded(px(radius))
        .border(px(GROUP_RING_WIDTH))
        .border_color(c.p.accent.opacity(0.45))
        .into_any_element()
}

pub fn group_drop_ring(c: &Chrome, shown: f32) -> AnyElement {
    let tokens = row_look::tokens_of(c);
    let (alpha, y, blur) = GROUP_LIFT;
    div()
        .absolute()
        .inset_0()
        .debug_selector(|| "group-drop-ring".into())
        .rounded(px(row_look::chrome_radius()))
        .border(px(GROUP_RING_WIDTH))
        .border_color(tokens.drop_mark)
        .bg(tokens.folder_drop_fill)
        .shadow(vec![crate::primitives::controls::shadow(
            gpui::Hsla::black().opacity(alpha),
            y,
            blur,
        )])
        .opacity(shown)
        .flex()
        .items_center()
        .justify_end()
        .pr(px(sidebar::ROW_TRAILING))
        .child(icon(Icon::Folder, GROUP_GLYPH, tokens.drop_mark))
        .into_any_element()
}

pub fn split_preview(c: &Chrome, tab: &Tab, look: drag::PreviewLook, active: bool) -> AnyElement {
    let half = look.half;
    let (rest, empty) = drag::active_pane_tones(c);
    let corner = (row_look::chrome_radius() - PANE_INSET).max(0.0);
    let height = sidebar::row_height() - PANE_INSET * 2.0;
    let pane = div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .rounded(px(corner))
        .bg(rest)
        .pl(px(6.))
        .pr(px(2.))
        .flex()
        .items_center()
        .gap(px(4.))
        .child(render_favicon(
            &c.favicon(tab),
            c.look.icon_points(14.),
            c.p,
        ))
        .child(fade_label(tab_title(tab), c.p.text_tab, c.points(12.)));
    let dragged =
        drag::live_drag(c.window.id.as_str()).and_then(|id| c.state.tab(id.as_str()).cloned());
    let slot = div()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .rounded(px(corner))
        .bg(empty)
        .pl(px(6.))
        .pr(px(2.))
        .flex()
        .items_center()
        .gap(px(4.))
        .when_some(dragged, |d, moving| {
            d.child(render_favicon(
                &c.favicon(&moving),
                c.look.icon_points(14.),
                c.p,
            ))
            .child(fade_label(
                tab_title(&moving),
                c.p.text_selected,
                c.points(12.),
            ))
        });
    let frame = div()
        .absolute()
        .inset_0()
        .rounded(px(row_look::chrome_radius()))
        .when(!active, |d| d.bg(c.p.tab_selected))
        .opacity(look.shown);
    let Some(width) = look.width else {
        let (first, second) = match half {
            drag::SplitHalf::Left => (slot.into_any_element(), pane.into_any_element()),
            drag::SplitHalf::Right => (pane.into_any_element(), slot.into_any_element()),
        };
        return frame
            .p(px(PANE_INSET))
            .flex()
            .gap(px(PANE_GAP))
            .child(first)
            .child(second)
            .into_any_element();
    };
    let inset = f32::from(px(PANE_INSET));
    let gap = f32::from(px(PANE_GAP));
    let slot_w = ((width - inset * 2.0 - gap) / 2.0).max(0.0);
    let pitch = slot_w + gap;
    let place = |x: f32, d: gpui::Div| {
        d.absolute()
            .top(px(PANE_INSET))
            .left(Pixels::from(inset + x))
            .w(Pixels::from(slot_w))
            .flex_none()
    };
    frame
        .child(place((1.0 - look.to_left) * pitch, slot))
        .child(place(look.to_left * pitch, pane))
        .into_any_element()
}

pub fn split_row(
    c: &Chrome,
    split: &Arc<SplitView>,
    tabs: &[Arc<Tab>],
    row_width: f32,
) -> AnyElement {
    note_row_built();
    let key = drag::split_row_key(split.id.as_str());
    let Some(lead) = tabs.first() else {
        return div().into_any_element();
    };
    let row = split_row_body(c, split, tabs, row_width, &key);
    let row = attach_split_drag(row, c, &key, tabs, row_width);
    keyed_row_wrapper(
        c,
        &key,
        lead,
        RowTarget::split_row(c, &key),
        row.into_any_element(),
    )
}

fn split_drag_width(window: &str, key: &TabId, fallback: f32) -> f32 {
    list_motion::row_rect(window, key).map_or(fallback, |(_, _, width)| {
        crate::scale::points(Pixels::from(width))
    })
}

fn attach_split_drag(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    key: &TabId,
    tabs: &[Arc<Tab>],
    row_width: f32,
) -> gpui::Stateful<gpui::Div> {
    let Some(lead) = tabs.first() else {
        return row;
    };
    let mut payload = drag_payload(c, lead);
    payload.tab = key.clone();
    let source = c.drag_source();
    let lead = Arc::clone(lead);
    let ids: Vec<TabId> = tabs.iter().map(|t| t.id.clone()).collect();
    let window = c.window.id.as_str().to_owned();
    let press_key = window.clone();
    let drops = DropContext::new(c);
    let begin_drops = drops.clone();
    let id = key.clone();
    row.on_mouse_down(MouseButton::Left, move |event, _, _| {
        drag::note_press(&press_key, event.position)
    })
    .on_drag(payload, move |_, grab, window_ref, cx| {
        let props = source.snapshot();
        let c = props.chrome().ink();
        let row_width = split_drag_width(&window, &id, row_width);
        let mut ghost = Ghost::new(&c, &lead, DragKind::Row, row_width, 0.0);
        ghost.count = ids.len();
        ghost.art = Some(crate::sidebar::split_rules::ghost_panes(&c, &ids));
        drag::begin(&window, &id, DragKind::Row, &begin_drops, grab, &ghost);
        hover_card::dismiss(&window, window_ref, cx);
        window_ref.refresh();
        ghost.card = ghost.card.snapped(window_ref);
        cx.new(|_| ghost.view())
    })
    .on_drop(move |drag: &TabDrag, window, cx| drops.drop(drag, window, cx))
}

pub const PANE_CLOSE_INSET: f32 = 2.0;
pub const PANE_LEADING: f32 = 6.0;
pub const PANE_LABEL_GAP: f32 = 6.0;
pub const PANE_SPEAKER_PAD: f32 = 2.0;
pub const PANE_ICON: f32 = 14.0;
pub fn pane_title_size() -> f32 {
    crate::primitives::tokens::type_size::small()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneShape {
    pub height: f32,
    pub corner: f32,
    pub close_box: f32,
    pub close_corner: f32,
}

pub fn split_pane_shape() -> PaneShape {
    let height = sidebar::row_height() - PANE_INSET * 2.0;
    let corner = (row_look::chrome_radius() - PANE_INSET).max(0.0);
    PaneShape {
        height,
        corner,
        close_box: height - PANE_CLOSE_INSET * 2.0,
        close_corner: (corner - PANE_CLOSE_INSET).max(0.0),
    }
}

pub fn split_pane_width(row_width: f32, panes: usize) -> f32 {
    let panes = panes.max(1) as f32;
    ((row_width - PANE_INSET * 2.0 - PANE_GAP * (panes - 1.0)) / panes).max(0.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneLeads {
    pub favicon: bool,
    pub speaker: bool,
}

pub fn pane_speaker_width(icon: f32) -> f32 {
    icon + PANE_SPEAKER_PAD + PANE_LABEL_GAP
}

pub fn pane_favicon_width(icon: f32) -> f32 {
    icon + PANE_LABEL_GAP
}

pub fn pane_controls_width(shape: PaneShape) -> f32 {
    PANE_LEADING + shape.close_box + PANE_CLOSE_INSET * 2.0
}

pub fn pane_leads(pane_width: f32, icon: f32, speaker: bool, shape: PaneShape) -> PaneLeads {
    let room = pane_width - pane_controls_width(shape);
    let favicon = pane_favicon_width(icon);
    if speaker {
        let speaker_width = pane_speaker_width(icon);
        if room >= favicon + speaker_width {
            return PaneLeads {
                favicon: true,
                speaker: true,
            };
        }
        if room >= speaker_width {
            return PaneLeads {
                favicon: false,
                speaker: true,
            };
        }
    }
    PaneLeads {
        favicon: room >= favicon,
        speaker: false,
    }
}

pub fn pane_icon_gives_way(pane_width: f32, icon: f32, shape: PaneShape) -> bool {
    !pane_leads(pane_width, icon, false, shape).favicon
}

pub fn split_pane_hover_key(window: &str) -> String {
    format!("{window}:split-panes")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneFill {
    pub rest: Option<gpui::Hsla>,
    pub hover: Option<gpui::Hsla>,
    pub pressed: gpui::Hsla,
}

pub fn split_pane_fill(tones: drag::PaneTones, row_active: bool, current: bool) -> PaneFill {
    PaneFill {
        rest: match (row_active, current) {
            (true, true) => Some(tones.selected),
            (true, false) => Some(tones.rest),
            (false, _) => None,
        },
        hover: (!current).then_some(tones.hover),
        pressed: tones.pressed,
    }
}

fn split_pane_close(c: &Chrome, tab: &Tab, shape: PaneShape) -> AnyElement {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    let empty = crate::content::split_empty::shows_split_empty(c.state, tab);
    div()
        .flex_none()
        .ml(px(PANE_CLOSE_INSET))
        .w(px(shape.close_box))
        .flex()
        .items_center()
        .justify_center()
        .debug_selector({
            let id = tab.id.clone();
            move || format!("split-pane-close:{}", id.as_str())
        })
        .child(
            close_button(c, tab)
                .glyph(row_look::CLOSE_GLYPH.min(shape.close_box))
                .square(shape.close_box, shape.close_corner)
                .on_click(move |event, window, cx| {
                    let msg = crate::sidebar::split_rules::pane_close_msg(
                        &id,
                        event.modifiers().alt,
                        empty,
                    );
                    emit.send(msg, window, cx);
                }),
        )
        .into_any_element()
}

#[derive(Clone)]
struct PaneGrip {
    key: TabId,
    first: Arc<Tab>,
    panes: std::rc::Rc<Vec<TabId>>,
    index: usize,
    row_width: f32,
    drops: DropContext,
}

fn attach_pane_drag(
    pane: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    tab: &Arc<Tab>,
    grip: PaneGrip,
) -> gpui::Stateful<gpui::Div> {
    let window = c.window.id.as_str().to_owned();
    let press_key = window.clone();
    let source = c.drag_source();
    let dragged = Arc::clone(tab);
    let id = tab.id.clone();
    let held = drag::press_picks_whole_split(&window);
    let mut payload = drag_payload(c, tab);
    payload.whole = Some(crate::window::chrome::WholeSplit {
        key: grip.key.clone(),
        held: held.clone(),
    });
    pane.on_mouse_down(MouseButton::Left, move |event, _, _| {
        drag::note_press(&press_key, event.position);
        held.set(event.modifiers.alt);
    })
    .on_drag(payload, move |drag, grab, window_ref, cx| {
        let props = source.snapshot();
        let c = props.chrome().ink();
        let row_width = split_drag_width(&window, &grip.key, grip.row_width);
        let pane_width = split_pane_width(row_width, grip.panes.len());
        let offset = PANE_INSET + grip.index as f32 * (pane_width + PANE_GAP);
        let mut picked = if drag.dragged() == &grip.key {
            let mut whole = Ghost::new(&c, &grip.first, DragKind::Row, row_width, 0.0);
            whole.count = grip.panes.len();
            whole.art = Some(crate::sidebar::split_rules::ghost_panes(&c, &grip.panes));
            whole.lead = (-offset, -PANE_INSET);
            drag::begin(&window, &grip.key, DragKind::Row, &grip.drops, grab, &whole);
            whole
        } else {
            let mut ghost = Ghost::new(&c, &dragged, DragKind::Row, drag::row_ghost_width(&c), 0.0);
            ghost.chip = Some((pane_width, offset));
            drag::begin(&window, &id, DragKind::Row, &grip.drops, grab, &ghost);
            drag::begin_pane(
                &window,
                drag::PaneDrag {
                    split: grip.key.clone(),
                    panes: grip.panes.clone(),
                    from: grip.index,
                    lead: f32::from(px(PANE_INSET)),
                    content: f32::from(px((row_width - PANE_INSET * 2.0).max(0.0))),
                },
            );
            ghost
        };
        hover_card::dismiss(&window, window_ref, cx);
        window_ref.refresh();
        picked.card = picked.card.snapped(window_ref);
        cx.new(|_| picked.view())
    })
}

fn pane_speaker(
    c: &Chrome,
    tab: &Tab,
    frame: crate::sidebar::tab_badge_motion::SpeakerFrame,
    shown: bool,
    side: f32,
    ink: gpui::Hsla,
) -> Option<AnyElement> {
    if !frame.visible() {
        return None;
    }
    let width = side + PANE_SPEAKER_PAD;
    let glyph = animated_speaker_glyph(frame, c.points(11.), ink);
    let content = if shown {
        speaker_badge(
            c,
            tab,
            SpeakerBadge {
                id: "pane-mute",
                size: (width, side),
                radius: row_look::close_radius(),
                backing: None,
            },
            glyph,
        )
        .relative()
        .flex_none()
        .opacity(frame.presence)
        .scale(frame.scale())
        .active(|s| pressed_scale(s, crate::primitives::tokens::press_scale::ICON))
        .into_any_element()
    } else {
        div()
            .flex_none()
            .w(px(width))
            .h(px(side))
            .flex()
            .items_center()
            .justify_center()
            .opacity(frame.presence)
            .scale(frame.scale())
            .child(glyph)
            .into_any_element()
    };
    Some(
        div()
            .flex_none()
            .w(px(width * frame.presence))
            .h(px(side))
            .mr(px(PANE_LABEL_GAP * frame.presence))
            .when(!shown, |this| this.overflow_hidden())
            .flex()
            .items_center()
            .child(content)
            .when(frame.moving, |this| this.child(frame_pump()))
            .into_any_element(),
    )
}

fn split_pane(
    c: &Chrome,
    tab: &Arc<Tab>,
    row_active: bool,
    tones: drag::PaneTones,
    pane_width: f32,
    grip: PaneGrip,
) -> AnyElement {
    let current = c.is_active(&tab.id);
    let mut shape = split_pane_shape();
    let hover_key = split_pane_hover_key(c.window.id.as_str());
    let redraw = crate::window::panes::redraw_part();
    let item = tab.id.as_str().to_owned();
    let hovered = row_look::is_hovered(&hover_key, &item);
    let closes = hovered && !c.renaming_tab(&tab.id);
    let room = (pane_width - 2.0 * PANE_CLOSE_INSET).max(0.0);
    shape.close_box = shape.close_box.min(room);
    let leading = PANE_LEADING.min(room - shape.close_box);
    let icon_size = c.look.icon_points(PANE_ICON);
    let mute = ardia_state::mute::mute_state(c.state, tab);
    let speaker_shown = tab.live.audible || mute.is_some();
    let speaker_frame = crate::sidebar::tab_badge_motion::speaker(
        c.window.id.as_str(),
        &tab.id,
        speaker_shown,
        mute.is_some(),
    );
    let leads = pane_leads(pane_width, icon_size, speaker_frame.visible(), shape);
    let fill = split_pane_fill(tones, row_active, current);
    let (fade, fading) = if fill.hover.is_some() {
        row_look::hover_fade(&hover_key, &item)
    } else {
        (0.0, false)
    };
    let shown = match fill.hover {
        Some(hover) if fade > 0.0 => Some(row_look::mix(fill.rest, hover, fade)),
        _ => fill.rest,
    };
    let ink = if current {
        c.p.text_selected
    } else {
        c.p.text_tab
    };
    let marks = row_look::shown_marks(c.state, tab, current, hovered);
    let ink = marks.title_ink(ink);
    let name = SharedString::from(shown_title(c, tab));
    let title = if c.renaming_tab(&tab.id) {
        div()
            .flex_1()
            .min_w_0()
            .debug_selector(|| "rename-input".into())
            .child(c.rename_input.clone())
            .into_any_element()
    } else {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .self_stretch()
            .child(
                fade_label(name.clone(), ink, c.points(pane_title_size()))
                    .weight(FontWeight::NORMAL),
            )
            .into_any_element()
    };
    let pressed = fill.pressed;
    let defer_pick = c.layout.peek.is_some() || shows_another_split(c, &tab.id);
    let emit = c.emit.clone();
    let id = tab.id.clone();
    let chip = div()
        .id(row_id("pane", tab.id.as_str()))
        .a11y_button(name)
        .aria_selected(current)
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            emit.send(
                Msg::PickTab {
                    tab: id.clone(),
                    toggle: false,
                    range: false,
                },
                window,
                cx,
            );
        })
        .debug_selector({
            let id = tab.id.clone();
            move || format!("split-pane:{}", id.as_str())
        })
        .flex_1()
        .min_w_0()
        .h(px(shape.height))
        .rounded(px(shape.corner))
        .pl(px(leading))
        .pr(px(PANE_CLOSE_INSET))
        .flex()
        .items_center()
        .when_some(shown, |this, color| this.bg(color))
        .when(fading, |this| this.child(frame_pump()))
        .active(move |style| style.bg(pressed))
        .on_hover(crate::sidebar::scroll_hold::held_hover(
            c.window.id.as_str().to_owned(),
            format!("split-half:{item}"),
            move |hovered, window, cx| {
                row_look::set_hovered(&hover_key, &item, *hovered, redraw, window, cx)
            },
        ))
        .on_mouse_down(MouseButton::Left, pick(c, tab, defer_pick))
        .when(defer_pick, |row| row.on_click(pick_on_click(c, tab)))
        .on_mouse_up(MouseButton::Left, |_, _, _| {
            crate::press_telemetry::note_press_released()
        })
        .on_mouse_down(MouseButton::Right, menu(c, tab))
        .on_mouse_down(MouseButton::Middle, middle_press(c, tab))
        .on_mouse_up(MouseButton::Middle, middle_release(c, tab))
        .on_mouse_up_out(MouseButton::Middle, middle_cancel(c, tab))
        .when(leads.favicon, |this| {
            let favicon = c.favicon(tab);
            let lift = row_look::favicon_lift(c.look, &favicon);
            this.child(
                div()
                    .flex_none()
                    .relative()
                    .mr(px(PANE_LABEL_GAP))
                    .when(marks.icon_dimmed(), |this| {
                        this.opacity(marks.icon_opacity(&lift))
                    })
                    .children(row_look::favicon_chip(&lift, icon_size))
                    .child(render_favicon(&favicon, icon_size, c.p)),
            )
        })
        .when(leads.speaker, |this| {
            this.children(pane_speaker(
                c,
                tab,
                speaker_frame,
                speaker_shown,
                icon_size,
                ink,
            ))
        })
        .child(title)
        .when(closes, |this| this.child(split_pane_close(c, tab, shape)));
    attach_pane_drag(chip, c, tab, grip).into_any_element()
}

fn split_row_body(
    c: &Chrome,
    split: &Arc<SplitView>,
    tabs: &[Arc<Tab>],
    row_width: f32,
    key: &TabId,
) -> gpui::Stateful<gpui::Div> {
    let active = tabs.iter().any(|t| c.is_active(&t.id));
    let tones = drag::split_pane_tones(c, active);
    let pane_width = split_pane_width(row_width, tabs.len());
    let preview = drag::split_half(c, key);
    let full_half = drag::full_split_half(c, key);
    let drops = DropContext::new(c);
    let ids = std::rc::Rc::new(tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>());
    let room = drag::pane_room(c, key);
    let shape = split_pane_shape();
    let lead_tab = tabs.first().cloned();
    let panes = tabs.iter().enumerate().filter_map(|(index, tab)| {
        let grip = PaneGrip {
            key: key.clone(),
            first: lead_tab.clone()?,
            panes: ids.clone(),
            index,
            row_width,
            drops: drops.clone(),
        };
        let chip = split_pane(c, tab, active, tones, pane_width, grip);
        match &room {
            None => Some(chip),
            Some(room) => {
                let (_, x, w) = room.slots.iter().find(|(id, ..)| *id == tab.id)?;
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .left(Pixels::from(*x))
                        .w(Pixels::from(*w))
                        .flex()
                        .child(chip)
                        .into_any_element(),
                )
            }
        }
    });
    let panes: Vec<AnyElement> = match &room {
        None => panes.collect(),
        Some(room) => vec![
            div()
                .relative()
                .flex_1()
                .h(px(shape.height))
                .debug_selector(|| "split-pane-room".into())
                .children(panes)
                .when(room.moving, |d| d.child(frame_pump()))
                .into_any_element(),
        ],
    };
    let hold = drag::group_hold(c, key);
    let paint_active = active
        && !crate::sidebar::active_indicator::vertical_gliding_to(
            c.window.id.as_str(),
            c.sections
                .profile
                .as_ref()
                .unwrap_or(&c.window.profile_id)
                .as_str(),
            key,
        );
    let row = row_shell(
        row_id("split", split.id.as_str()),
        c,
        paint_active,
        false,
        0.0,
    )
    .debug_selector({
        let id = split.id.clone();
        move || format!("split-row:{}", id.as_str())
    })
    .px(px(PANE_INSET));
    match preview {
        None => row.gap(px(PANE_GAP)).children(panes),
        Some(look) => row
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(PANE_GAP))
                    .opacity(1.0 - look.shown)
                    .children(panes),
            )
            .child(split_row_preview(c, tabs, look, active))
            .when(look.moving, |d| d.child(frame_pump())),
    }
    .when_some(hold, |row, (shown, moving)| {
        row.child(group_drop_ring(c, shown))
            .when(moving, |d| d.child(frame_pump()))
    })
    .when_some(full_half, |row, half| {
        row.child(
            div()
                .absolute()
                .inset_0()
                .debug_selector(|| "split-drop-half".into())
                .child(drag::split_halves(
                    half,
                    row_look::tokens_of(c).split_drop_fill,
                )),
        )
    })
}

pub fn preview_slots(width: f32, panes: usize) -> (f32, f32) {
    let inset = f32::from(px(PANE_INSET));
    let gap = f32::from(px(PANE_GAP));
    let slots = (panes + 1) as f32;
    let slot = ((width - inset * 2.0 - gap * (slots - 1.0)) / slots).max(0.0);
    (slot, slot + gap)
}

fn split_row_preview(
    c: &Chrome,
    tabs: &[Arc<Tab>],
    look: drag::PreviewLook,
    active: bool,
) -> AnyElement {
    let (rest, empty) = drag::active_pane_tones(c);
    let corner = (row_look::chrome_radius() - PANE_INSET).max(0.0);
    let height = sidebar::row_height() - PANE_INSET * 2.0;
    let frame = div()
        .absolute()
        .inset_0()
        .debug_selector(|| "split-row-preview".into())
        .rounded(px(row_look::chrome_radius()))
        .when(!active, |d| d.bg(c.p.tab_selected))
        .opacity(look.shown);
    let Some(width) = look.width else {
        return frame.into_any_element();
    };
    let (slot_w, pitch) = preview_slots(width, tabs.len());
    let dragged =
        drag::live_drag(c.window.id.as_str()).and_then(|id| c.state.tab(id.as_str()).cloned());
    let inset = f32::from(px(PANE_INSET));
    let place = |x: f32| {
        div()
            .absolute()
            .top(px(PANE_INSET))
            .left(Pixels::from(inset + x))
            .w(Pixels::from(slot_w))
            .h(px(height))
            .rounded(px(corner))
            .flex_none()
    };
    let shift = look.to_left * pitch;
    frame
        .child(
            place((1.0 - look.to_left) * tabs.len() as f32 * pitch)
                .bg(empty)
                .pl(px(6.))
                .pr(px(2.))
                .flex()
                .items_center()
                .gap(px(4.))
                .when_some(dragged, |d, moving| {
                    d.child(render_favicon(
                        &c.favicon(&moving),
                        c.look.icon_points(14.),
                        c.p,
                    ))
                    .child(fade_label(
                        tab_title(&moving),
                        c.p.text_selected,
                        c.points(12.),
                    ))
                }),
        )
        .children(tabs.iter().enumerate().map(|(i, tab)| {
            place(i as f32 * pitch + shift)
                .bg(rest)
                .pl(px(6.))
                .pr(px(2.))
                .flex()
                .items_center()
                .gap(px(4.))
                .child(render_favicon(
                    &c.favicon(tab),
                    c.look.icon_points(14.),
                    c.p,
                ))
                .child(fade_label(tab_title(tab), c.p.text_tab, c.points(12.)))
        }))
        .into_any_element()
}

fn new_tab_tooltip(c: &Chrome) -> String {
    let title = match crate::keybindings::hint(c.state, "newTab") {
        Some(keys) => format!("New Tab {keys}"),
        None => "New Tab".to_owned(),
    };
    format!(
        "{title} — {}-click to open in Split View",
        if cfg!(target_os = "macos") {
            "⌥"
        } else {
            "Alt"
        }
    )
}

pub fn set_new_tab_floor(page: &str, floor: Option<gpui::Pixels>) {
    NEW_TAB_FLOORS.with(|floors| {
        let mut floors = floors.borrow_mut();
        match floor {
            Some(floor) => {
                floors.insert(page.to_owned(), floor);
            }
            None => {
                floors.remove(page);
            }
        }
    });
}

fn new_tab_floor(page: &str) -> Option<gpui::Pixels> {
    NEW_TAB_FLOORS.with(|floors| floors.borrow().get(page).copied())
}

struct HeldAtFloor {
    page: String,
    child: AnyElement,
}

impl gpui::Element for HeldAtFloor {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        match new_tab_floor(&self.page).filter(|floor| bounds.top() > *floor) {
            Some(floor) => window.with_element_offset(
                gpui::point(gpui::Pixels::ZERO, floor - bounds.top()),
                |window| {
                    self.child.prepaint(window, cx);
                },
            ),
            None => {
                self.child.prepaint(window, cx);
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.child.paint(window, cx);
    }
}

pub fn sliding_new_tab_row(c: &Chrome) -> AnyElement {
    let window = c.window.id.as_str();
    HeldAtFloor {
        page: format!("{window}:{}", c.window.profile_id),
        child: list_motion::sliding(
            window,
            &TabId::from(NEW_TAB_ROW_KEY),
            c.window.profile_id.as_str(),
            !crate::sidebar::pager::paging(window),
            new_tab_row(c, true),
        )
        .into_any_element(),
    }
    .into_any_element()
}

pub const NEW_TAB_ROW_KEY: &str = "~new-tab-row";

pub fn list_end_gap(c: &Chrome) -> Option<AnyElement> {
    let window = c.window.id.as_str();
    let (height, moving) = drag_motion::end_room(window).unwrap_or_else(|| {
        let local_end = drag::live_spot(window) == Some(DropSpot::RowsEnd);
        let open = local_end || drag::incoming(c) == Some(drag::Incoming::End);
        let height = if open {
            px(sidebar::row_pitch()).into()
        } else {
            0.0
        };
        (height, false)
    });
    (height > 0.0 || moving).then(|| {
        div()
            .debug_selector(|| "sidebar-list-end-gap".into())
            .flex_none()
            .h(Pixels::from(height))
            .when(moving, |this| this.child(frame_pump()))
            .into_any_element()
    })
}

pub fn new_tab_row(c: &Chrome, at_list_end: bool) -> AnyElement {
    let p = *c.p;
    let tokens = row_look::tokens_of(c);
    let quiet = row_look::quiet(c);
    let emit = c.emit.clone();
    let hover = if quiet {
        tokens.quiet_hover
    } else {
        p.tab_hover
    };
    let pressed = if quiet {
        tokens.quiet_pressed
    } else {
        p.tab_pressed
    };
    let label_ink = if quiet {
        p.text_tab.alpha(tokens.quiet_faint_text)
    } else {
        tokens.new_tab_label
    };
    let hover_ink = if quiet {
        p.text_tab.alpha(tokens.quiet_text)
    } else {
        tokens.new_tab_label
    };
    let plus_ink = if quiet {
        label_ink
    } else {
        tokens.new_tab_icon
    };
    let plus_hover = if quiet {
        hover_ink
    } else {
        tokens.new_tab_icon
    };
    let show_tab_menu_button = c.state.settings.show_tab_menu_button;
    let end_sidebar = c.layout.sidebar.or(c.layout.peek).map(|r| (r.x, r.w));
    let end_emit = c.emit.clone();
    let cross_window = c.window.id.clone();
    let land_window = c.window.id.clone();
    let land_emit = c.emit.clone();
    let land_store = c.host.store().clone();
    let land_out_window = c.window.id.clone();
    let land_out_emit = c.emit.clone();
    let land_out_store = land_store.clone();
    let drops = DropContext::new(c);
    let end_key = c.window.id.as_str().to_owned();
    let new_tab_key = c.window.id.as_str().to_owned();
    let hover_key = c.window.id.as_str().to_owned();
    let redraw = crate::window::panes::redraw_part();
    let (new_tab_fade, new_tab_fading) = row_look::hover_fade(&hover_key, "new-tab-row");
    let row_hovered = row_look::is_hovered(&hover_key, "new-tab-row");
    let size = row_look::icon_size(c);
    let plus = if quiet { c.points(10.) } else { c.points(13.) };
    div()
        .id("new-tab-wrap")
        .flex_none()
        .flex()
        .flex_col()
        .on_drag_move::<TabDrag>(move |event, window, cx| {
            drag::note_cross_move(&cross_window, event, window, cx);
            drag::note_sidebar(&end_key, end_sidebar);
            drag::point_moved(&end_key, event.event.position, window, cx);
            drag::aim_edge(
                &end_key,
                &end_emit,
                end_sidebar,
                event.event.position,
                window,
                cx,
            );
        })
        .on_drop(move |drag: &TabDrag, window, cx| drops.drop(drag, window, cx))
        .on_drop({
            let emit = c.emit.clone();
            let window_id = c.window.id.clone();
            move |paths: &gpui::ExternalPaths, window, cx| {
                if let Some(msg) = drag::file_drop(&window_id, None, paths) {
                    emit.send(msg, window, cx);
                }
            }
        })
        .on_drag_move::<gpui::ExternalItems>({
            let key = c.window.id.as_str().to_owned();
            move |event, window, _| {
                drag::external_moved(&key, event.bounds, event.event.position, None, window)
            }
        })
        .on_drop({
            let emit = c.emit.clone();
            let window_id = c.window.id.clone();
            move |items: &gpui::ExternalItems, window, cx| {
                drag::external_index(window_id.as_str(), &[]);
                if let Some(msg) = drag::items_drop(&window_id, None, items) {
                    emit.send(msg, window, cx);
                }
                window.refresh();
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, w, cx| {
            drag::land_cross(&land_window, &land_store, &land_emit, w, cx)
        })
        .on_mouse_up_out(MouseButton::Left, move |_, w, cx| {
            drag::land_cross(&land_out_window, &land_out_store, &land_out_emit, w, cx)
        })
        .child(drag::note_window_bounds(c))
        .children(at_list_end.then(|| list_end_gap(c)).flatten())
        .children(drag_motion::landing_ghost(c.window.id.as_str()))
        .when(drag::external_live(c), |this| this.child(frame_pump()))
        .children(drag::edge_glow(c))
        .children(crate::sidebar::selected_pill::selected_row_pill(c))
        .child(
            div()
                .id("new-tab-row")
                .debug_selector(|| "new-tab-row".into())
                .on_hover(move |hovered, window, cx| {
                    row_look::set_hovered(&hover_key, "new-tab-row", *hovered, redraw, window, cx)
                })
                .group("new-tab-row")
                .relative()
                .children(crate::sidebar::paint_log::probe(|| {
                    crate::sidebar::paint_log::Probe {
                        mark: crate::sidebar::paint_log::Mark::NewTabRow,
                        key: SharedString::from(NEW_TAB_ROW_KEY),
                        text: SharedString::from("New Tab"),
                        icon: true,
                        active: false,
                        stand_in: false,
                    }
                }))
                .flex_none()
                .h(px(sidebar::row_height()))
                .flex()
                .items_center()
                .rounded(px(row_look::chrome_radius()))
                .child(
                    div()
                        .id("new-tab-press")
                        .a11y_button("New Tab")
                        .flex_1()
                        .h_full()
                        .pl(px(sidebar::ROW_CONTENT_LEFT))
                        .pr(px(new_tab_press_right(show_tab_menu_button)))
                        .rounded(px(row_look::chrome_radius()))
                        .flex()
                        .items_center()
                        .gap(px(TITLE_GAP))
                        .when(new_tab_fade > 0.0, |d| d.bg(hover.opacity(new_tab_fade)))
                        .when(new_tab_fading, |d| d.child(frame_pump()))
                        .active(move |style| style.bg(pressed))
                        .tooltip(tooltip(new_tab_tooltip(c).into(), c.p))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            hover_card::dismiss(&new_tab_key, window, cx)
                        })
                        .on_click({
                            let emit = c.emit.clone();
                            move |event, window, cx| {
                                let msg = if event.modifiers().alt {
                                    Msg::command("openSplitPane")
                                } else {
                                    Msg::command("newTab")
                                };
                                emit.send(msg, window, cx);
                            }
                        })
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            cx.stop_propagation();
                            emit.send(
                                Msg::Menu(Some((MenuTarget::NewTab, event.position))),
                                window,
                                cx,
                            );
                        })
                        .child(
                            div()
                                .flex_none()
                                .size(px(size))
                                .relative()
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .group_hover("new-tab-row", |s| s.opacity(0.))
                                        .child(icon(Icon::Plus, plus, plus_ink)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .opacity(0.)
                                        .group_hover("new-tab-row", |s| s.opacity(1.))
                                        .child(icon(Icon::Plus, plus, plus_hover)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(row_look::title_size(c)))
                                .text_color(label_ink)
                                .group_hover("new-tab-row", move |s| s.text_color(hover_ink))
                                .whitespace_nowrap()
                                .child(crate::i18n::t("New Tab")),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(sidebar::ROW_TRAILING))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .when(show_tab_menu_button, |this| {
                            this.child(
                                div()
                                    .when(quiet, |d| {
                                        d.opacity(0.).group_hover("new-tab-row", |s| s.opacity(1.))
                                    })
                                    .child(
                                        IconButton::new("new-tab-overflow", Icon::ChevronDown, c.p)
                                            .glyph(10.)
                                            .square(
                                                row_look::CLOSE_BOX,
                                                crate::sidebar::row_look::close_radius(),
                                            )
                                            .color(if row_hovered {
                                                p.text_secondary
                                            } else {
                                                p.text_tertiary
                                            })
                                            .fills(p.toolbar_hover, p.toolbar_pressed)
                                            .tooltip("Open and recently closed tabs", c.p)
                                            .on_click({
                                                let emit = c.emit.clone();
                                                move |event, window, cx| {
                                                    let at = event.position();
                                                    emit.send(
                                                        Msg::Menu(Some((
                                                            MenuTarget::SidebarOverflow,
                                                            at,
                                                        ))),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            }),
                                    ),
                            )
                        }),
                ),
        )
        .into_any_element()
}

pub fn new_tab_press_right(show_tab_menu_button: bool) -> f32 {
    if show_tab_menu_button {
        sidebar::ROW_TRAILING + row_look::CLOSE_BOX + sidebar::ROW_TRAILING
    } else {
        sidebar::ROW_TRAILING * 2.0
    }
}

#[cfg(test)]
mod split_row_tests {
    use super::*;

    fn tones() -> drag::PaneTones {
        drag::PaneTones {
            rest: gpui::red(),
            hover: gpui::green(),
            pressed: gpui::blue(),
            selected: gpui::black(),
        }
    }

    #[test]
    fn the_shown_pane_wears_the_selected_tone_and_never_a_hover() {
        let shown = split_pane_fill(tones(), true, true);
        assert_eq!(shown.rest, Some(gpui::black()));
        assert_eq!(shown.hover, None);
        let other = split_pane_fill(tones(), true, false);
        assert_eq!(other.rest, Some(gpui::red()));
        assert_eq!(other.hover, Some(gpui::green()));
        let idle = split_pane_fill(tones(), false, false);
        assert_eq!(idle.rest, None);
        assert_eq!(idle.pressed, gpui::blue());
    }

    #[test]
    fn panes_share_the_row_and_a_narrow_pane_drops_its_icon_for_the_close() {
        let shape = split_pane_shape();
        assert!((shape.close_box - (shape.height - 2.0 * PANE_CLOSE_INSET)).abs() < 1e-4);
        let two = split_pane_width(240.0, 2);
        assert!((two - (240.0 - 2.0 * PANE_INSET - PANE_GAP) / 2.0).abs() < 1e-4);
        let three = split_pane_width(240.0, 3);
        assert!(three < two);
        assert!(!pane_icon_gives_way(two, PANE_ICON, shape));
        assert!(pane_icon_gives_way(40.0, PANE_ICON, shape));
    }
}

#[cfg(test)]
mod close_button_tests {
    use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, point, px};

    use crate::tests::support::Browser;

    fn row_bounds(
        browser: &Browser,
        cx: &mut TestAppContext,
        tab: &ardia_state::TabId,
    ) -> Bounds<Pixels> {
        let selector: &'static str =
            Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str());
        browser.settle_rows(cx);
        browser.bounds(cx, selector).expect("the row is drawn")
    }

    fn point_at(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        visual.run_until_parked();
        browser.redraw(cx);
    }

    fn two_tabs(cx: &mut TestAppContext) -> (Browser, ardia_state::TabId, ardia_state::TabId) {
        let browser = Browser::open(cx);
        let first = browser.new_tab(cx, "https://a.test/");
        let second = browser.new_tab(cx, "https://b.test/");
        (browser, first, second)
    }

    #[gpui::test]
    fn the_close_button_shows_on_the_hovered_row_in_the_same_frame(cx: &mut TestAppContext) {
        let (browser, first, _) = two_tabs(cx);
        let row = row_bounds(&browser, cx, &first);
        point_at(&browser, cx, row.center());
        let close = browser
            .bounds(cx, "row-close")
            .expect("the hovered row shows its close button");
        assert!(row.contains(&close.center()));
        assert_eq!(row_bounds(&browser, cx, &first), row);
    }

    #[gpui::test]
    fn the_close_button_goes_when_the_pointer_leaves(cx: &mut TestAppContext) {
        let (browser, first, _) = two_tabs(cx);
        let row = row_bounds(&browser, cx, &first);
        point_at(&browser, cx, row.center());
        assert!(browser.bounds(cx, "row-close").is_some());
        point_at(&browser, cx, point(row.right() + px(400.), row.center().y));
        assert!(browser.bounds(cx, "row-close").is_none());
    }

    #[gpui::test]
    fn the_selected_row_shows_no_close_button_until_hovered(cx: &mut TestAppContext) {
        let (browser, _, second) = two_tabs(cx);
        assert_eq!(browser.active(), second);
        let row = row_bounds(&browser, cx, &second);
        point_at(&browser, cx, point(row.right() + px(400.), row.center().y));
        assert!(browser.bounds(cx, "row-close").is_none());
        point_at(&browser, cx, row.center());
        let close = browser
            .bounds(cx, "row-close")
            .expect("the hovered selected row shows it");
        assert!(row.contains(&close.center()));
    }

    #[gpui::test]
    fn a_row_being_renamed_shows_no_close_button(cx: &mut TestAppContext) {
        let (browser, first, _) = two_tabs(cx);
        let row = row_bounds(&browser, cx, &first);
        point_at(&browser, cx, row.center());
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_click(row.center(), Modifiers::none());
        visual.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: row.center(),
            modifiers: Modifiers::none(),
            click_count: 2,
        });
        visual.run_until_parked();
        browser.redraw(cx);
        assert!(browser.bounds(cx, "rename-input").is_some());
        assert!(browser.bounds(cx, "row-close").is_none());
    }
}
