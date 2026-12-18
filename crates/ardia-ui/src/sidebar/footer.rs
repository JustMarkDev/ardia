use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use ardia_theme::layout::sidebar;
use gpui::{
    Animation, AnimationExt, AnyElement, ElementId, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, deferred, div, prelude::*,
};

use crate::chrome_slots::SlotId;
use crate::msg::{MenuTarget, Msg};
use crate::popovers::downloads::ButtonSpot;
use crate::primitives::controls::EmptyDrag;
use crate::sidebar::header::{
    DOWNLOADS_SIZE, downloads_button, downloads_in_footer, footer_downloads_inset, has_downloads,
    reserve_downloads_space, window_drag,
};
use crate::sidebar::pager::with_pager;
use crate::sidebar::update_button;
use crate::window::chrome::Chrome;

pub const SWITCHER_ICON_CELL: f32 = 26.0;
pub const SWITCHER_ICON: f32 = 11.0;
pub const FOOTER_BOTTOM_GAP: f32 = 3.0;
pub const DOT_TOOLTIP_LIFT: f32 = 18.25;
pub const TOOLTIP_DEBOUNCE: Duration = Duration::from_millis(500);
pub const DOT_DRAG_START: f32 = 4.0;
pub const DOT_SETTLE: Duration = ardia_theme::motion::duration::BASE;
pub const SQUEEZED_DOT_GAP: f32 = ardia_theme::tokens::space::XXS;
pub const SQUEEZED_CELL_MIN: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitcherLevels {
    pub selected: f32,
    pub hovered: f32,
    pub idle: f32,
}

impl SwitcherLevels {
    pub fn of(self, selected: bool) -> f32 {
        if selected { self.selected } else { self.idle }
    }

    pub fn at(self, distance: f32, rest: f32) -> f32 {
        let near = (1.0 - distance.abs()).clamp(0.0, 1.0);
        rest + (self.selected - rest) * near
    }
}

pub fn switcher_levels(icon: bool) -> SwitcherLevels {
    if icon {
        SwitcherLevels {
            selected: 1.0,
            hovered: 0.7,
            idle: 0.42,
        }
    } else {
        SwitcherLevels {
            selected: sidebar::SWITCHER_ALPHA_SELECTED,
            hovered: sidebar::SWITCHER_ALPHA_HOVERED,
            idle: sidebar::SWITCHER_ALPHA_REST,
        }
    }
}

pub fn switcher_cell(icon: bool) -> f32 {
    if icon {
        SWITCHER_ICON_CELL
    } else {
        sidebar::SWITCHER_ITEM
    }
}

pub fn switcher_band_top() -> f32 {
    (sidebar::FOOTER_HEIGHT - FOOTER_BOTTOM_GAP - sidebar::SWITCHER_BAND_HEIGHT) / 2.0
}

pub fn on_pixel_grid(width: f32, pixel: f32) -> f32 {
    (width / pixel).ceil() * pixel
}

pub fn switcher_icons(
    icons: Vec<Option<String>>,
    active: Option<usize>,
    room: f32,
    pixel: f32,
) -> Vec<Option<String>> {
    let fits = |marks: &[Option<String>]| -> bool {
        marks
            .iter()
            .map(|i| on_pixel_grid(switcher_cell(i.is_some()), pixel))
            .sum::<f32>()
            <= room
    };
    if fits(&icons) {
        return icons;
    }
    let only_active: Vec<Option<String>> = icons
        .into_iter()
        .enumerate()
        .map(|(index, icon)| if Some(index) == active { icon } else { None })
        .collect();
    if fits(&only_active) {
        only_active
    } else {
        only_active.iter().map(|_| None).collect()
    }
}

pub fn dots_row_room(width: f32, side_room: f32) -> f32 {
    if side_room > sidebar::INSET {
        width - side_room
    } else {
        width - 2.0 * sidebar::INSET
    }
}

pub fn fitted_cells(icons: &[Option<String>], room: f32, pixel: f32) -> Option<Vec<f32>> {
    let natural: Vec<f32> = icons
        .iter()
        .map(|i| on_pixel_grid(switcher_cell(i.is_some()), pixel))
        .collect();
    if natural.iter().sum::<f32>() <= room || icons.iter().any(Option::is_some) {
        return Some(natural);
    }
    let share = room.max(0.0) / icons.len() as f32;
    let cell = (share / pixel).floor() * pixel;
    (cell >= SQUEEZED_CELL_MIN).then(|| vec![cell; icons.len()])
}

pub fn within_row(widths: &[f32], index: usize, offset: f32) -> f32 {
    let start: f32 = widths.iter().take(index).sum();
    let end: f32 = widths.iter().sum::<f32>() - widths.get(index).copied().unwrap_or(0.0);
    offset.clamp(-start, (end - start).max(-start))
}

pub fn dot_size(cell: f32) -> f32 {
    sidebar::SWITCHER_DOT
        .min(cell - SQUEEZED_DOT_GAP)
        .max(cell / 2.0)
}

pub fn dots_row_left_inset(width: f32, row: f32, side_room: f32) -> f32 {
    (row + 2.0 * side_room - width).clamp(0.0, side_room.max(0.0))
}

pub fn side_room_beside_downloads() -> f32 {
    footer_downloads_inset() + DOWNLOADS_SIZE + 4.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DotDrag {
    pub shift: f32,
    pub to: usize,
}

pub fn dot_drag(widths: &[f32], from: usize, dx: f32) -> DotDrag {
    let starts: Vec<f32> = widths
        .iter()
        .scan(0.0, |sum, w| {
            let start = *sum;
            *sum += w;
            Some(start)
        })
        .collect();
    let width = widths.get(from).copied().unwrap_or(0.0);
    let start = starts.get(from).copied().unwrap_or(0.0);
    let total: f32 = widths.iter().sum();
    let shift = dx.max(-start).min(total - start - width);
    let center = start + width / 2.0 + shift;
    let to = widths
        .iter()
        .enumerate()
        .filter(|(j, w)| {
            *j != from && {
                let mid = starts[*j] + *w / 2.0;
                if *j < from {
                    mid < center
                } else {
                    mid <= center
                }
            }
        })
        .count();
    DotDrag { shift, to }
}

pub fn dot_shifts(widths: &[f32], from: usize, to: usize) -> Vec<f32> {
    let gap = widths.get(from).copied().unwrap_or(0.0);
    (0..widths.len())
        .map(|j| {
            if j == from {
                0.0
            } else if from < j && j <= to {
                -gap
            } else if to <= j && j < from {
                gap
            } else {
                0.0
            }
        })
        .collect()
}

pub fn moved_order(ids: &[ProfileId], from: usize, to: usize) -> Vec<ProfileId> {
    let mut out = ids.to_vec();
    if from >= out.len() || from == to {
        return out;
    }
    let id = out.remove(from);
    out.insert(to.min(out.len()), id);
    out
}

#[derive(Clone, Debug)]
struct Reorder {
    id: ProfileId,
    started: bool,
    shift: f32,
    to: usize,
}

#[derive(Clone, Copy, Debug)]
struct Tween {
    from: f32,
    to: f32,
    start: Instant,
}

impl Tween {
    fn value(&self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / DOT_SETTLE.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        self.from + (self.to - self.from) * eased
    }

    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= DOT_SETTLE
    }
}

#[derive(Default)]
struct FooterState {
    down_x: f32,
    reorder: Option<Reorder>,
    tweens: HashMap<ProfileId, Tween>,
    hovered: Option<(ProfileId, Instant)>,
    pressed: Option<ProfileId>,
}

crate::window::forget::window_state! {
    static FOOTERS: HashMap<String, FooterState>;
}

fn with_footer<R>(window: &str, f: impl FnOnce(&mut FooterState) -> R) -> R {
    FOOTERS.with(|footers| f(footers.borrow_mut().entry(window.to_owned()).or_default()))
}

pub fn footer_moving(window: &str, now: Instant) -> bool {
    with_footer(window, |s| s.tweens.values().any(|t| !t.done(now)))
}

#[derive(Clone)]
struct DotPayload;

fn shifted(state: &mut FooterState, id: &ProfileId, target: f32, now: Instant) -> f32 {
    let current = state.tweens.get(id).map_or(0.0, |t| t.value(now));
    let retarget = state
        .tweens
        .get(id)
        .is_none_or(|t| (t.to - target).abs() > f32::EPSILON);
    if retarget {
        state.tweens.insert(
            id.clone(),
            Tween {
                from: current,
                to: target,
                start: now,
            },
        );
    }
    state.tweens.get(id).map_or(target, |t| t.value(now))
}

fn tooltip_above(c: &Chrome, name: SharedString, cell: f32, key: String) -> AnyElement {
    let p = *c.surface().p;
    deferred(
        div()
            .absolute()
            .left(px(cell / 2.0 - 140.0))
            .w(px(280.0))
            .bottom(px(sidebar::SWITCHER_BAND_HEIGHT / 2.0 + DOT_TOOLTIP_LIFT))
            .flex()
            .justify_center()
            .child(
                crate::primitives::controls::tooltip_above_plate_raw(name.clone(), &p)
                    .relative()
                    .children(crate::sidebar::paint_log::probe(|| {
                        crate::sidebar::paint_log::Probe {
                            mark: crate::sidebar::paint_log::Mark::ProfileTooltip,
                            key: name.clone(),
                            text: name,
                            icon: false,
                            active: false,
                            stand_in: false,
                        }
                    })),
            )
            .with_animation(
                ElementId::Name(SharedString::from(key)),
                Animation::new(TOOLTIP_DEBOUNCE),
                |this, delta| this.opacity(if delta < 1.0 { 0.0 } else { 1.0 }),
            ),
    )
    .into_any_element()
}

fn mark(
    host: &dyn crate::host::UiHost,
    icon: Option<&str>,
    cell: f32,
    color: gpui::Hsla,
    opacity: f32,
) -> AnyElement {
    if let Some(name) = crate::icon_picker::symbols::icon_symbol(icon) {
        return div()
            .opacity(opacity)
            .child(crate::icon_picker::symbols::symbol(
                host,
                name,
                SWITCHER_ICON,
                SWITCHER_ICON_CELL,
                crate::icon_picker::symbols::SymbolWeight::Semibold,
                color,
            ))
            .into_any_element();
    }
    match icon {
        Some(text) => div()
            .w(px(SWITCHER_ICON_CELL))
            .flex()
            .justify_center()
            .text_size(px(SWITCHER_ICON))
            .line_height(px(SWITCHER_ICON_CELL))
            .text_color(color)
            .opacity(opacity)
            .child(SharedString::from(text.to_owned()))
            .into_any_element(),
        None => div()
            .size(px(dot_size(cell)))
            .rounded_full()
            .bg(color.opacity(opacity))
            .into_any_element(),
    }
}

pub fn dots_shown(c: &Chrome) -> bool {
    c.state.settings.show_profile_dots
        && !crate::sidebar::header::minimal_parts_hidden(c)
        && !ardia_theme::theme_look::hides("profile")
        && c.state.profile_order.len() > 1
        && c.window.kind != WindowKind::Incognito
}

pub fn footer_update_fit(c: &Chrome) -> update_button::Fit {
    use update_button::Fit;
    let dots = if dots_shown(c) {
        c.state.profile_order.len() as f32 * switcher_cell(false)
    } else {
        0.0
    };
    let room = c.layout.sidebar_width - 2.0 * footer_side_room_for(c, Fit::Label);
    if room >= dots { Fit::Label } else { Fit::Icon }
}

pub fn footer_side_room(c: &Chrome) -> f32 {
    footer_side_room_for(c, footer_update_fit(c))
}

fn footer_side_room_for(c: &Chrome, fit: update_button::Fit) -> f32 {
    let downloads = downloads_in_footer(c) && reserve_downloads_space(c);
    let update = if in_footer_update(c) {
        update_button::slot(c, fit)
    } else {
        0.0
    };
    match (downloads, update > 0.0) {
        (false, false) => sidebar::INSET,
        (true, false) => side_room_beside_downloads(),
        (false, true) => footer_downloads_inset() + update,
        (true, true) => side_room_beside_downloads() + update,
    }
}

fn in_footer_update(c: &Chrome) -> bool {
    downloads_in_footer(c) && update_button::pending(c).is_some()
}

fn dots(c: &Chrome, side_room: f32, position: f32) -> AnyElement {
    let p = *c.p;
    let window_id = c.window.id.clone();
    let key = window_id.as_str().to_owned();
    let ids = c.state.profile_order.clone();
    let width = c.layout.sidebar_width;
    let saved: Vec<Option<String>> = ids
        .iter()
        .map(|id| {
            c.state
                .profile(id.as_str())
                .and_then(|profile| profile.switcher_icon().map(str::to_owned))
        })
        .collect();
    let pixel = 1.0 / crate::scale::current();
    let active = ids.iter().position(|id| *id == c.window.profile_id);
    let room = dots_row_room(width, side_room);
    let icons = switcher_icons(saved, active, room, pixel);
    let Some(widths) = fitted_cells(&icons, room, pixel) else {
        with_footer(&key, |s| s.reorder = None);
        crate::sidebar::drag::with_drag(&key, |s| {
            s.profiles.dot = None;
        });
        return div().id("profile-switcher").into_any_element();
    };
    let row: f32 = widths.iter().sum();
    let now = crate::sidebar::motion_clock::now();
    let (reorder, hovered, pressed) = with_footer(&key, |s| {
        (s.reorder.clone(), s.hovered.clone(), s.pressed.clone())
    });
    let reordering = reorder.as_ref().is_some_and(|r| r.started);
    let tab_dragging = crate::sidebar::drag::live_drag(&key).is_some();
    let shifts = reorder.as_ref().filter(|r| r.started).and_then(|r| {
        let from = ids.iter().position(|id| *id == r.id)?;
        let to = dot_drag(&widths, from, r.shift).to;
        Some((from, dot_shifts(&widths, from, to), r.shift))
    });
    let offsets: Vec<f32> = with_footer(&key, |s| {
        ids.iter()
            .enumerate()
            .map(|(j, id)| match &shifts {
                Some((from, _, own)) if *from == j => {
                    s.tweens.remove(id);
                    *own
                }
                Some((_, targets, _)) => shifted(s, id, targets[j], now),
                None => shifted(s, id, 0.0, now),
            })
            .enumerate()
            .map(|(j, offset)| within_row(&widths, j, offset))
            .collect()
    });
    let left = if side_room > sidebar::INSET {
        dots_row_left_inset(width, row, side_room)
    } else {
        0.0
    };
    let commit = {
        let emit = c.emit.clone();
        let key = key.clone();
        let ids = ids.clone();
        let widths = widths.clone();
        move |window: &mut gpui::Window, cx: &mut gpui::App| {
            let done = with_footer(&key, |s| s.reorder.take());
            window.refresh();
            let Some(done) = done.filter(|d| d.started) else {
                return;
            };
            let Some(from) = ids.iter().position(|id| *id == done.id) else {
                return;
            };
            let to = dot_drag(&widths, from, done.shift).to;
            if from != to {
                with_footer(&key, |s| s.tweens.clear());
                ardia_telemetry::counts::count("profile_dot_reorders");
                emit.send(
                    Msg::Store(Action::ReorderProfiles {
                        order: moved_order(&ids, from, to),
                    }),
                    window,
                    cx,
                );
            }
            window.refresh();
        }
    };
    let commit_up = commit.clone();
    let drag_move = {
        let key = key.clone();
        let ids = ids.clone();
        let widths = widths.clone();
        move |event: &gpui::DragMoveEvent<DotPayload>,
              window: &mut gpui::Window,
              _: &mut gpui::App| {
            let x = crate::scale::points(event.event.position.x);
            with_footer(&key, |s| {
                let down = s.down_x;
                let Some(reorder) = s.reorder.as_mut() else {
                    return;
                };
                let dx = x - down;
                if !reorder.started && dx.abs() <= DOT_DRAG_START {
                    return;
                }
                reorder.started = true;
                if let Some(from) = ids.iter().position(|id| *id == reorder.id) {
                    let drag = dot_drag(&widths, from, dx);
                    reorder.shift = drag.shift;
                    reorder.to = drag.to;
                }
            });
            window.refresh();
        }
    };
    let cells = ids.iter().enumerate().filter_map(|(index, id)| {
        let profile = c.state.profile(id.as_str())?;
        let icon = icons.get(index).cloned().flatten();
        let levels = switcher_levels(icon.is_some());
        let is_hovered = hovered.as_ref().is_some_and(|(h, _)| h == id);
        let rest = if is_hovered {
            levels.hovered
        } else {
            levels.idle
        };
        let opacity = levels.at(index as f32 - position, rest);
        let cell = widths.get(index).copied().unwrap_or(0.0);
        let name = SharedString::from(profile.name.clone());
        let lifted = reorder.as_ref().is_some_and(|r| r.started && r.id == *id);
        let pressed_here = reorder.as_ref().is_some_and(|r| !r.started && r.id == *id);
        let held = crate::sidebar::drag_profiles::holding(&key, id);
        let dot_target = crate::sidebar::drag_profiles::DotTarget {
            window: window_id.clone(),
            profile: id.clone(),
            shown: c.window.profile_id.clone(),
            index,
            emit: c.emit.clone(),
        };
        let dot_drop = dot_target.clone();
        let show_tip = is_hovered && !reordering && !tab_dragging && pressed.as_ref() != Some(id);
        let tip_key = hovered
            .as_ref()
            .map(|(_, at)| format!("dot-tip:{key}:{id}:{at:?}"))
            .unwrap_or_default();
        let hover_key = key.clone();
        let down_key = key.clone();
        let click_key = key.clone();
        let hover_id = id.clone();
        let down_id = id.clone();
        let click_id = id.clone();
        let emit = c.emit.clone();
        let window_for_click = window_id.clone();
        let has_icon = icon.is_some();
        Some(
            crate::primitives::controls::TabControl::action(
                SharedString::from(format!("profile-dot:{id}")),
                name.clone(),
                sidebar::SWITCHER_BAND_HEIGHT,
                0.,
            )
            .a11y_toggled(c.window.profile_id == *id)
            .when(c.window.profile_id != *id, |this| {
                this.observe_control_click(crate::press_telemetry::dead_click::PROFILE_SWITCH)
            })
            .relative()
            .flex_none()
            .left(px(offsets.get(index).copied().unwrap_or(0.0)))
            .when(lifted, |this| this.occlude())
            .w(px(cell))
            .justify_center()
            .debug_selector({
                let id = id.clone();
                move || format!("profile-dot:{id}")
            })
            .on_hover(move |hovered, window, _| {
                with_footer(&hover_key, |s| {
                    if *hovered {
                        s.hovered = Some((hover_id.clone(), crate::sidebar::motion_clock::now()));
                    } else if s.hovered.as_ref().is_some_and(|(h, _)| *h == hover_id) {
                        s.hovered = None;
                        s.pressed = None;
                    }
                });
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                let x = crate::scale::points(event.position.x);
                with_footer(&down_key, |s| {
                    s.down_x = x;
                    s.reorder = Some(Reorder {
                        id: down_id.clone(),
                        started: false,
                        shift: 0.0,
                        to: 0,
                    });
                });
                window.refresh();
            })
            .on_drag(DotPayload, |_, _, _, cx| cx.new(|_| EmptyDrag))
            .on_drag_move::<crate::window::chrome::TabDrag>(move |event, window, cx| {
                dot_target.moved(event.bounds, event.event.position, window, cx)
            })
            .on_drop(move |drag: &crate::window::chrome::TabDrag, window, cx| {
                dot_drop.dropped(drag, window, cx)
            })
            .on_mouse_down(MouseButton::Right, {
                let emit = c.emit.clone();
                let id = id.clone();
                move |event, window, cx| {
                    cx.stop_propagation();
                    emit.send(
                        Msg::Menu(Some((MenuTarget::ProfileItem(id.clone()), event.position))),
                        window,
                        cx,
                    );
                }
            })
            .on_click(move |_, window, cx| {
                let started = with_footer(&click_key, |s| {
                    s.pressed = Some(click_id.clone());
                    s.reorder.take().is_some_and(|r| r.started)
                });
                if started {
                    return;
                }
                crate::press_telemetry::note_switcher_press(
                    window_for_click.as_str(),
                    click_id.as_str(),
                    has_icon,
                );
                page_to_profile(&window_for_click, &click_id, index, &emit, window, cx);
            })
            .when(show_tip, |this| {
                this.child(tooltip_above(c, name.clone(), cell, tip_key))
            })
            .when(lifted || held, |this| {
                this.child(crate::profiles::hold_plate(icon.is_some(), cell, &p))
            })
            .child(
                div()
                    .debug_selector(|| "profile-dot-mark".into())
                    .when(pressed_here, |this| {
                        this.scale(crate::primitives::tokens::press_scale::ICON)
                    })
                    .child(mark(
                        c.host.as_ref(),
                        icon.as_deref(),
                        cell,
                        p.mark,
                        opacity,
                    )),
            )
            .into_any_element(),
        )
    });
    div()
        .id("profile-switcher")
        .debug_selector(|| "profile-switcher".into())
        .w_full()
        .h(px(sidebar::FOOTER_HEIGHT))
        .flex()
        .flex_col()
        .items_center()
        .pl(px(left))
        .child(
            div()
                .mt(px(switcher_band_top()))
                .h(px(sidebar::SWITCHER_BAND_HEIGHT))
                .flex()
                .flex_row()
                .on_drag_move(drag_move)
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    commit_up(window, cx)
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| commit(window, cx))
                .children(cells),
        )
        .into_any_element()
}

pub fn page_to_profile(
    window_id: &ardia_state::WindowId,
    profile: &ProfileId,
    index: usize,
    emit: &crate::msg::Emit,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    crate::sidebar::hover_card::interrupt(window_id.as_str(), window, cx);
    crate::sidebar::strip_hover::interrupt(window_id.as_str(), window);
    crate::sidebar::row_look::clear_hovered(window_id.as_str());
    with_pager(window_id.as_str(), |pager| {
        pager.page_to(profile, index, crate::sidebar::motion_clock::now(), true)
    });
    emit.send(
        Msg::Store(Action::SwitchProfile {
            window: window_id.clone(),
            profile: profile.clone(),
        }),
        window,
        cx,
    );
    window.refresh();
}

pub const BOTTOM_FIELD_ABOVE: f32 = 6.0;
pub const BOTTOM_FIELD_BELOW: f32 = 8.0;

pub fn bottom_field(c: &Chrome) -> bool {
    c.layout.sidebar_shows_address()
        && !c.state.minimalism_in(c.window.id.as_str())
        && !ardia_theme::theme_look::hides("addressField")
        && ardia_theme::theme_look::address_field_bottom()
}

fn bottom_field_band(c: &Chrome) -> f32 {
    if bottom_field(c) {
        BOTTOM_FIELD_ABOVE + crate::window::layout::ARC_FIELD_ROW + BOTTOM_FIELD_BELOW
    } else {
        0.0
    }
}

fn dots_band(c: &Chrome) -> f32 {
    if dots_shown(c) || (has_downloads(c) && downloads_in_footer(c)) || in_footer_update(c) {
        sidebar::FOOTER_HEIGHT
    } else {
        0.0
    }
}

pub const PLUGIN_FOOTER_BAND: f32 = sidebar::FOOTER_HEIGHT;

fn plugin_band(c: &Chrome) -> f32 {
    if crate::chrome_slots::shown_in(SlotId::SidebarFooter, c.window.id.as_str()) {
        PLUGIN_FOOTER_BAND
    } else {
        0.0
    }
}

fn stock_height(c: &Chrome) -> f32 {
    dots_band(c) + bottom_field_band(c)
}

pub fn footer_height(c: &Chrome) -> f32 {
    stock_height(c) + plugin_band(c)
}

pub fn footer(c: &Chrome, position: f32) -> Option<AnyElement> {
    let band = plugin_band(c);
    if band <= 0.0 {
        return stock_footer(c, position);
    }
    let stock = stock_footer(c, position);
    Some(
        div()
            .debug_selector(|| "sidebar-footer-slot".into())
            .flex_none()
            .flex()
            .flex_col()
            .mx(px(-sidebar::INSET))
            .px(px(sidebar::INSET))
            .h(px(stock_height(c) + band))
            .overflow_hidden()
            .child(crate::chrome_slots::compose(
                SlotId::SidebarFooter,
                c.window.id.as_str(),
                c.active.map(|tab| tab.id.as_str()),
                || stock.unwrap_or_else(|| div().into_any_element()),
            ))
            .into_any_element(),
    )
}

fn stock_footer(c: &Chrome, position: f32) -> Option<AnyElement> {
    let height = stock_height(c);
    if height <= 0.0 {
        return None;
    }
    let footer_downloads = has_downloads(c) && downloads_in_footer(c);
    let footer_update = in_footer_update(c);
    let side_room = footer_side_room(c);
    let emit = c.emit.clone();
    Some(
        window_drag(div())
            .id("sidebar-footer")
            .debug_selector(|| "sidebar-footer".into())
            .flex_none()
            .relative()
            .mx(px(-sidebar::INSET))
            .h(px(height))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                emit.send(
                    Msg::Menu(Some((MenuTarget::NewTab, event.position))),
                    window,
                    cx,
                )
            })
            .when(bottom_field(c), |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(sidebar::INSET))
                        .right(px(sidebar::INSET))
                        .top(px(BOTTOM_FIELD_ABOVE))
                        .child(crate::sidebar::sidebar_address_field(c)),
                )
            })
            .when(dots_shown(c), |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .child(dots(c, side_room, position)),
                )
            })
            .when(footer_downloads || footer_update, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(footer_downloads_inset()))
                        .bottom(px(footer_downloads_inset()))
                        .h(px(DOWNLOADS_SIZE))
                        .flex()
                        .items_center()
                        .gap(px(update_button::GAP))
                        .when(footer_downloads, |this| {
                            this.child(downloads_button(c, ButtonSpot::Footer))
                        })
                        .when(footer_update, |this| {
                            this.children(update_button::update_button(c, footer_update_fit(c)))
                        }),
                )
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_band_sits_above_the_footer_gap() {
        assert_eq!(switcher_band_top(), 5.0);
        assert_eq!(
            switcher_band_top() + sidebar::SWITCHER_BAND_HEIGHT + FOOTER_BOTTOM_GAP + 5.0,
            sidebar::FOOTER_HEIGHT
        );
    }

    #[test]
    fn switcher_marks_use_the_legacy_cells_and_levels() {
        assert_eq!(switcher_cell(false), 12.0);
        assert_eq!(switcher_cell(true), 26.0);
        let dots = switcher_levels(false);
        assert_eq!((dots.selected, dots.hovered, dots.idle), (0.85, 0.4, 0.2));
        let icons = switcher_levels(true);
        assert_eq!(icons.of(true), 1.0);
        assert_eq!(icons.of(false), 0.42);
    }

    #[test]
    fn a_dot_brightens_as_its_page_comes_into_view() {
        let dots = switcher_levels(false);
        assert_eq!(dots.at(0.0, 0.2), 0.85);
        assert_eq!(dots.at(1.0, 0.2), 0.2);
        assert!((dots.at(0.5, 0.2) - 0.525).abs() < 1e-6);
        assert_eq!(dots.at(-3.0, 0.4), 0.4);
    }

    #[test]
    fn icons_fall_back_to_dots_when_they_do_not_fit() {
        let icons = vec![Some("🏠".to_owned()), None];
        assert_eq!(switcher_icons(icons.clone(), Some(0), 100.0, 1.0), icons);
        assert_eq!(switcher_icons(icons.clone(), None, 100.0, 1.0), icons);
        assert_eq!(
            switcher_icons(icons.clone(), Some(1), 30.0, 1.0),
            vec![None, None]
        );
        assert_eq!(
            switcher_icons(icons.clone(), None, 30.0, 1.0),
            vec![None, None]
        );
        assert_eq!(
            switcher_icons(icons, None, 38.0, 1.0 / 0.85),
            vec![None, None]
        );
    }

    #[test]
    fn squeezed_dots_fill_whole_pixels_inside_the_room() {
        let dots = vec![None; 13];
        assert_eq!(fitted_cells(&dots, 85.0, 1.0), Some(vec![6.0; 13]));
        assert_eq!(fitted_cells(&dots, 85.0, 0.5), Some(vec![6.5; 13]));
        assert_eq!(fitted_cells(&dots, 200.0, 1.0), Some(vec![12.0; 13]));
        let many = vec![None; 25];
        assert_eq!(fitted_cells(&many, 300.0, 1.25), Some(vec![11.25; 25]));
        assert_eq!(fitted_cells(&dots, 50.0, 1.0), None);
        assert_eq!(within_row(&[6.0; 13], 12, -200.0), -72.0);
        assert_eq!(within_row(&[6.0; 13], 0, 200.0), 72.0);
        assert_eq!(dot_size(12.0), 6.0);
        assert_eq!(dot_size(6.0), 4.0);
        assert_eq!(dot_size(2.0), 1.0);
    }

    fn emoji(count: usize) -> Vec<Option<String>> {
        vec![Some("🏠".to_owned()); count]
    }

    fn only_icon_at(count: usize, at: usize) -> Vec<Option<String>> {
        (0..count)
            .map(|i| (i == at).then(|| "🏠".to_owned()))
            .collect()
    }

    #[test]
    fn the_active_profile_keeps_its_icon_when_the_others_fall_back_to_dots() {
        let default_room = ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH - 2.0 * sidebar::INSET;
        assert_eq!(default_room, 172.0);
        for count in [7, 11] {
            let wide = SWITCHER_ICON_CELL * count as f32;
            assert!(
                wide > default_room,
                "{count} icons overflow the default footer"
            );
            for active in [0, count / 2, count - 1] {
                assert_eq!(
                    switcher_icons(emoji(count), Some(active), default_room, 1.0),
                    only_icon_at(count, active),
                    "{count} profiles, active {active}"
                );
            }
        }
        let beside_downloads = dots_row_room(
            ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
            side_room_beside_downloads(),
        );
        assert_eq!(
            switcher_icons(emoji(5), Some(2), beside_downloads, 1.0),
            emoji(5)
        );
        assert_eq!(
            switcher_icons(emoji(6), Some(2), beside_downloads, 1.0),
            only_icon_at(6, 2)
        );
    }

    #[test]
    fn the_row_is_as_wide_as_dots_plus_one_icon_and_no_wider() {
        let n = 11;
        let needed = switcher_cell(false) * (n - 1) as f32 + switcher_cell(true);
        assert_eq!(
            switcher_icons(emoji(n), Some(4), needed, 1.0),
            only_icon_at(n, 4)
        );
        assert_eq!(
            switcher_icons(emoji(n), Some(4), needed - 0.5, 1.0),
            vec![None; n]
        );
    }

    #[test]
    fn an_active_profile_without_an_icon_leaves_every_mark_a_dot() {
        let mut icons = emoji(9);
        icons[3] = None;
        assert_eq!(
            switcher_icons(icons.clone(), Some(3), 172.0, 1.0),
            vec![None; 9]
        );
        assert_eq!(switcher_icons(icons, None, 172.0, 1.0), vec![None; 9]);
    }

    #[test]
    fn a_profile_that_is_not_in_the_row_keeps_no_icon() {
        assert_eq!(switcher_icons(emoji(9), Some(9), 172.0, 1.0), vec![None; 9]);
    }

    #[test]
    fn the_row_beside_downloads_moves_right_only_when_it_must() {
        assert_eq!(side_room_beside_downloads(), 41.0);
        assert_eq!(dots_row_left_inset(240.0, 48.0, 43.0), 0.0);
        assert_eq!(dots_row_left_inset(160.0, 104.0, 43.0), 30.0);
        assert_eq!(dots_row_left_inset(100.0, 104.0, 43.0), 43.0);
    }

    #[test]
    fn dragging_a_dot_reorders_by_its_centre() {
        let widths = [12.0, 12.0, 12.0, 12.0];
        assert_eq!(dot_drag(&widths, 0, 0.0), DotDrag { shift: 0.0, to: 0 });
        assert_eq!(dot_drag(&widths, 0, 13.0).to, 1);
        assert_eq!(dot_drag(&widths, 0, 100.0), DotDrag { shift: 36.0, to: 3 });
        assert_eq!(
            dot_drag(&widths, 3, -100.0),
            DotDrag {
                shift: -36.0,
                to: 0
            }
        );
        assert_eq!(dot_shifts(&widths, 0, 2), vec![0.0, -12.0, -12.0, 0.0]);
        assert_eq!(dot_shifts(&widths, 3, 1), vec![0.0, 12.0, 12.0, 0.0]);
        let ids: Vec<ProfileId> = ["a", "b", "c"].into_iter().map(ProfileId::new).collect();
        let moved = moved_order(&ids, 0, 2);
        assert_eq!(moved, vec![ids[1].clone(), ids[2].clone(), ids[0].clone()]);
    }

    #[gpui::test]
    fn the_profile_tooltip_appears_whole_once_its_delay_passes(cx: &mut gpui::TestAppContext) {
        use crate::sidebar::paint_log::{self, Mark};
        use crate::tests::support::{Browser, InWindow, hover, leak};
        let browser = Browser::open(cx);
        browser.act(
            cx,
            ardia_state::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            },
        );
        browser.redraw(cx);
        let other = browser
            .state()
            .profile_order
            .last()
            .cloned()
            .expect("two profiles");
        let dot = browser.drawn(cx, leak(format!("profile-dot:{other}")));
        paint_log::record(true);
        hover(&mut browser.visual(cx), dot.center());
        let ink = |cx: &mut gpui::TestAppContext| {
            browser.redraw(cx);
            let tip = paint_log::take()
                .into_iter()
                .rfind(|painted| painted.mark == Mark::ProfileTooltip)
                .expect("the tooltip is drawn")
                .bounds;
            cx.in_window(browser.handle.into(), |_, window, _| {
                let scale = window.scale_factor();
                let scaled = |x: gpui::Pixels| gpui::ScaledPixels(f32::from(x) * scale);
                let near = gpui::Bounds::from_corners(
                    gpui::point(scaled(tip.left()), scaled(tip.top())),
                    gpui::point(scaled(tip.right()), scaled(tip.bottom())),
                );
                window
                    .rendered_scene()
                    .quads
                    .iter()
                    .filter(|quad| quad.bounds.intersects(&near))
                    .map(|quad| quad.border_color.a)
                    .sum::<f32>()
            })
        };
        cx.executor()
            .advance_clock(TOOLTIP_DEBOUNCE + Duration::from_millis(8));
        let first = ink(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        let settled = ink(cx);
        paint_log::record(false);
        assert!(settled > 0.0, "the tooltip has a ring");
        assert!(
            (first - settled).abs() < 1e-3,
            "the tooltip fades in: {first} of {settled}"
        );
    }
}
