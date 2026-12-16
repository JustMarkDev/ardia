use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::TabId;
use ardia_theme::layout::sidebar;
use gpui::{
    AnchoredPositionMode, AnyElement, IntoElement, MouseButton, ParentElement, Pixels, Styled,
    anchored, deferred, div, point, prelude::*,
};

use crate::primitives::favicon::render_favicon;
use crate::primitives::glass::{GlassShadowSize, glass_shadow};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{border, capsule, shadow as shadow_token, shadows};
use crate::sidebar::{list_motion, row_look, scroll_edge};
use crate::window::chrome::Chrome;

pub const HEIGHT: f32 = 28.0;
pub const GAP: f32 = ardia_theme::tokens::space::S;
pub const ICON: f32 = 16.0;
pub const PAD_LEFT: f32 = 10.0;
pub const PAD_RIGHT: f32 = 9.0;
pub const ICON_GAP: f32 = ardia_theme::tokens::space::S;
pub const ARROW: f32 = 10.0;
pub const ENTER_SCALE_RISE: f32 = 13.0;
pub const EXIT_DROP: f32 = 2.0;
pub const ENTER_MS: u64 = 150;
pub const ENTER_SCALE: f32 = 0.2;
pub const EXIT_SCALE: f32 = 0.5;
pub const EXIT_MS: u64 = 60;
pub const SETTLE_MS: u64 = 400;
pub const REVEAL_MARGIN: f32 = ardia_theme::tokens::space::S;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
}

impl Side {
    fn outward(self) -> f32 {
        match self {
            Side::Above => -1.0,
            Side::Below => 1.0,
        }
    }
}

pub fn row_away(row_top: f32, row_height: f32, view_top: f32, view_bottom: f32) -> Option<Side> {
    if view_bottom <= view_top {
        return None;
    }
    if row_top + row_height <= view_top {
        Some(Side::Above)
    } else if row_top >= view_bottom {
        Some(Side::Below)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillPose {
    pub opacity: f32,
    pub travel: f32,
    pub scale: f32,
}

#[derive(Clone, Debug)]
pub struct PillTransition {
    pub side: Side,
    pub tab: TabId,
    pub entering: bool,
    from: PillPose,
    started: Instant,
    span: Duration,
}

impl PillTransition {
    fn enter_start(side: Side) -> PillPose {
        PillPose {
            opacity: 0.0,
            travel: ENTER_SCALE_RISE * side.outward(),
            scale: ENTER_SCALE,
        }
    }

    fn rest() -> PillPose {
        PillPose {
            opacity: 1.0,
            travel: 0.0,
            scale: 1.0,
        }
    }

    fn exit_end(side: Side) -> PillPose {
        PillPose {
            opacity: 0.0,
            travel: EXIT_DROP * side.outward(),
            scale: EXIT_SCALE,
        }
    }

    pub fn enter_fresh(side: Side, tab: TabId, now: Instant, still: bool) -> Self {
        Self {
            side,
            tab,
            entering: true,
            from: Self::enter_start(side),
            started: now,
            span: if still {
                Duration::ZERO
            } else {
                Duration::from_millis(ENTER_MS)
            },
        }
    }

    pub fn retarget(&self, entering: bool, now: Instant, still: bool) -> Self {
        let from = self.pose(now, still);
        let distance = if entering {
            (1.0 - from.opacity).clamp(0.0, 1.0)
        } else {
            from.opacity.clamp(0.0, 1.0)
        };
        let base = if entering { ENTER_MS } else { EXIT_MS };
        let ms = if still || distance < 1e-4 {
            0
        } else {
            ((base as f32) * distance).round().max(1.0) as u64
        };
        Self {
            side: self.side,
            tab: self.tab.clone(),
            entering,
            from,
            started: now,
            span: Duration::from_millis(ms),
        }
    }

    pub fn pose(&self, now: Instant, still: bool) -> PillPose {
        if still || self.span.is_zero() {
            return if self.entering {
                Self::rest()
            } else {
                Self::exit_end(self.side)
            };
        }
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / self.span.as_secs_f32())
        .clamp(0.0, 1.0);
        if self.entering {
            let (o, rest) = enter_progress(t);
            let done = 1.0 - rest;
            let target = Self::rest();
            PillPose {
                opacity: self.from.opacity + (target.opacity - self.from.opacity) * o,
                travel: self.from.travel + (target.travel - self.from.travel) * done,
                scale: self.from.scale + (target.scale - self.from.scale) * done,
            }
        } else {
            let (o, gone) = exit_progress(t);
            let target = Self::exit_end(self.side);
            PillPose {
                opacity: self.from.opacity * o,
                travel: self.from.travel + (target.travel - self.from.travel) * gone,
                scale: self.from.scale + (target.scale - self.from.scale) * gone,
            }
        }
    }

    pub fn running(&self, now: Instant, still: bool) -> bool {
        !still && !self.span.is_zero() && now.saturating_duration_since(self.started) < self.span
    }

    pub fn finished_exit(&self, now: Instant, still: bool) -> bool {
        !self.entering && !self.running(now, still)
    }
}

#[derive(Clone, Debug, Default)]
struct PillState {
    transition: Option<PillTransition>,
    selected: Option<TabId>,
    quiet_until: Option<Instant>,
    woken_for: Option<Instant>,
    page_left: Option<f32>,
    painted_page_left: Option<f32>,
    resting_top: Option<f32>,
}

pub fn note_page_left(slot_key: &str, left: f32) {
    PILLS.with(|cell| {
        let mut pills = cell.borrow_mut();
        let state = pills.entry(slot_key.to_owned()).or_default();
        state.painted_page_left = state.page_left.or(Some(left));
        state.page_left = Some(left);
    });
}

fn page_bounds(slot_key: &str) -> (f32, f32) {
    PILLS.with(|cell| {
        cell.borrow()
            .get(slot_key)
            .and_then(|state| Some((state.page_left?, state.painted_page_left?)))
            .unwrap_or((0.0, 0.0))
    })
}

crate::window::forget::window_state! {
    static PILLS: HashMap<String, PillState>;
}

pub fn enter_progress(t: f32) -> (f32, f32) {
    let eased = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(2);
    let opacity = if eased < 0.4 {
        eased / 0.4 * 0.85
    } else {
        0.85 + (eased - 0.4) / 0.6 * 0.15
    };
    (opacity, 1.0 - eased)
}

pub fn exit_progress(t: f32) -> (f32, f32) {
    let left = 1.0 - t.clamp(0.0, 1.0);
    let opacity = if left < 0.3 {
        left / 0.3 * 0.8
    } else {
        0.8 + (left - 0.3) / 0.7 * 0.2
    };
    (opacity, 1.0 - left)
}

pub fn listed_row(state: &ardia_state::BrowserState, window_key: &str, tab: &TabId) -> TabId {
    match state.split_of(tab.as_str()) {
        Some(split)
            if list_motion::row_top(window_key, tab).is_none()
                && ardia_state::tidy::split_row_panes(state, tab).contains(tab) =>
        {
            TabId::from(format!("~split:{}", split.id.as_str()).as_str())
        }
        _ => tab.clone(),
    }
}

fn away_now(window_key: &str, pill_key: &str, row: &TabId) -> bool {
    let view = scroll_edge::handle(pill_key).bounds();
    list_motion::row_top(window_key, row)
        .and_then(|top| {
            row_away(
                top,
                sidebar::row_height() * crate::scale::current(),
                f32::from(view.origin.y),
                f32::from(view.bottom()),
            )
        })
        .is_some()
}

fn settle_wake(
    window_key: String,
    pill_key: String,
    row: Option<TabId>,
    until: Instant,
) -> AnyElement {
    let redraw = crate::window::panes::redraw_part();
    gpui::canvas(
        move |_, window, cx| {
            let first = PILLS.with(|cell| {
                let mut pills = cell.borrow_mut();
                let state = pills.entry(pill_key.clone()).or_default();
                state.woken_for.replace(until) != Some(until)
            });
            if !first {
                return;
            }
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor()
                        .timer(until.saturating_duration_since(crate::sidebar::motion_clock::now()))
                        .await;
                    let _ = cx.update(|window, cx| {
                        if row
                            .as_ref()
                            .is_some_and(|row| away_now(&window_key, &pill_key, row))
                        {
                            redraw.run(window, cx);
                        }
                    });
                })
                .detach();
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

fn page_key(c: &Chrome) -> String {
    let (profile, _) =
        crate::sidebar::drag::page_of(c.sections.profile.as_ref(), &c.window.profile_id);
    format!("{}:{profile}", c.window.id)
}

pub fn active_on_page(c: &Chrome, slot_key: &str, active: Option<&TabId>) -> bool {
    let now = crate::sidebar::motion_clock::now();
    let still = crate::sidebar::motion_clock::still();
    let (active_pill, quiet) = PILLS.with(|cell| {
        let pills = cell.borrow();
        let Some(state) = pills.get(slot_key) else {
            return (false, false);
        };
        let visible = state
            .transition
            .as_ref()
            .is_some_and(|tr| !tr.finished_exit(now, still));
        let selected_changed = state.selected.is_some() && state.selected.as_ref() != active;
        let quiet = selected_changed || state.quiet_until.is_some_and(|until| now < until);
        (visible, quiet)
    });
    if active_pill {
        return true;
    }
    if quiet {
        return false;
    }
    let Some(active) = active else {
        return false;
    };
    let handle = scroll_edge::handle(slot_key);
    let view = handle.bounds();
    let scale = crate::scale::current();
    let row = listed_row(c.state, c.window.id.as_str(), active);
    let Some(top) = list_motion::row_top(c.window.id.as_str(), &row) else {
        return false;
    };
    row_away(
        top,
        sidebar::row_height() * scale,
        f32::from(view.origin.y),
        f32::from(view.bottom()),
    )
    .is_some()
}

pub fn selected_row_pill(c: &Chrome) -> Option<AnyElement> {
    let window_key = c.window.id.as_str().to_owned();
    let pill_key = page_key(c);
    let handle = scroll_edge::handle(&pill_key);
    let view = handle.bounds();
    let scale = crate::scale::current();
    let active = c.active.map(|t| t.id.clone());
    let now = crate::sidebar::motion_clock::now();
    let listed = active
        .as_ref()
        .map(|tab| listed_row(c.state, &window_key, tab));
    let side = listed.as_ref().and_then(|row| {
        let top = list_motion::row_top(&window_key, row)?;
        row_away(
            top,
            sidebar::row_height() * scale,
            f32::from(view.origin.y),
            f32::from(view.bottom()),
        )
    });
    let still = crate::sidebar::motion_clock::still();
    let transition = PILLS.with(|cell| {
        let mut pills = cell.borrow_mut();
        let state = pills.entry(pill_key.clone()).or_default();
        if state.selected != active {
            if state.selected.is_some() {
                state.quiet_until = Some(now + Duration::from_millis(SETTLE_MS));
            }
            state.selected = active.clone();
        }
        let quiet = state.quiet_until.is_some_and(|until| now < until);
        let wanted = if quiet {
            None
        } else {
            side.zip(active.clone())
        };
        match (state.transition.as_ref(), wanted) {
            (Some(tr), Some((side, tab))) if tr.side == side && tr.tab == tab => {
                if !tr.entering {
                    ardia_telemetry::counts::count("selected_row_pill_shows");
                    state.transition = Some(tr.retarget(true, now, still));
                }
            }
            (_, Some((side, tab))) => {
                ardia_telemetry::counts::count("selected_row_pill_shows");
                state.transition = Some(PillTransition::enter_fresh(side, tab, now, still));
            }
            (Some(tr), None) if tr.entering => {
                let next = tr.retarget(false, now, still);
                state.transition = (!next.finished_exit(now, still)).then_some(next);
            }
            (Some(tr), None) => {
                if tr.finished_exit(now, still) {
                    state.transition = None;
                }
            }
            (None, None) => {}
        }
        state.transition.clone()
    });
    let quiet_until = PILLS.with(|cell| {
        cell.borrow()
            .get(&pill_key)
            .and_then(|s| s.quiet_until)
            .filter(|until| now < *until)
    });
    let quiet_wake = quiet_until
        .map(|until| settle_wake(window_key.clone(), pill_key.clone(), listed.clone(), until));
    let Some(transition) = transition else {
        return quiet_wake;
    };
    if transition.finished_exit(now, still) {
        return quiet_wake;
    }
    let side = transition.side;
    let tab = c.state.tab(transition.tab.as_str())?.clone();
    let pose = transition.pose(now, still);
    let running = transition.running(now, still);
    let width = PAD_LEFT + ICON + ICON_GAP + ARROW + PAD_RIGHT;
    let (page_left, painted_left) = page_bounds(&pill_key);
    let view_left = f32::from(view.origin.x) + (page_left - painted_left) * scale;
    let stationary_left = f32::from(view.origin.x) - painted_left * scale;
    let view_width = f32::from(view.size.width);
    let clip_left = view_left.max(stationary_left);
    let clip_width =
        ((view_left + view_width).min(stationary_left + view_width) - clip_left).max(0.0);
    let x = view_left + (view_width - width * scale) / 2.0 - clip_left;
    let live_top = f32::from(view.origin.y)
        + match side {
            Side::Above => GAP * scale,
            Side::Below => f32::from(view.size.height) - (GAP + HEIGHT) * scale,
        };
    let resting_top = PILLS.with(|cell| {
        let mut pills = cell.borrow_mut();
        let state = pills.entry(pill_key.clone()).or_default();
        if transition.entering || state.resting_top.is_none() {
            state.resting_top = Some(live_top);
        }
        state.resting_top.unwrap_or(live_top)
    });
    let y = resting_top - f32::from(view.origin.y) + pose.travel * scale;
    let marks = row_look::row_marks(c.state, &tab);
    let favicon = c.favicon(&tab);
    let reveal_handle = handle;
    let reveal_key = window_key;
    let reveal_tab = listed.unwrap_or_else(|| tab.id.clone());
    let face = pill_face("selected-row-pill", side, c.look, &favicon, marks)
        .when(c.layout.sidebar.is_none(), |this| {
            this.on_drop::<crate::bookmarks_bar::BarDrag>(
                crate::bookmarks_bar::drop_on_floating_sidebar(c),
            )
        })
        .opacity(pose.opacity)
        .scale(pose.scale)
        .on_click(move |_, window, _| {
            ardia_telemetry::counts::count("selected_row_pill_presses");
            reveal(&reveal_handle, &reveal_key, &reveal_tab);
            window.refresh();
        })
        .when(running, |d| d.child(crate::sidebar::tab_row::frame_pump()))
        .children(quiet_wake);
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(gpui::px(0.), gpui::px(0.)))
                .child(
                    div()
                        .w(gpui::px(c.layout.width * scale))
                        .h(gpui::px(c.layout.height * scale))
                        .child(
                            div()
                                .absolute()
                                .left(gpui::px(clip_left))
                                .top(view.origin.y)
                                .w(gpui::px(clip_width))
                                .h(view.size.height)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .left(gpui::px(x))
                                        .top(gpui::px(y))
                                        .child(face),
                                ),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

pub(crate) fn pill_face(
    id: &'static str,
    side: Side,
    look: &crate::look::Look,
    favicon: &crate::primitives::favicon::Favicon,
    marks: row_look::RowMarks,
) -> gpui::Stateful<gpui::Div> {
    let p = &look.p;
    let radius = capsule(HEIGHT);
    let fill = if look.glass {
        p.tab_selected
    } else {
        p.theme_panel
    };
    let hover_fill = p.row_hover;
    let active_fill = p.toolbar_pressed;
    let lift = row_look::favicon_lift_on(look, favicon, row_look::surfaces_under(look, &[fill]));
    let arrow_ink = if look.glass { p.text } else { p.icon };
    div()
        .id(id)
        .a11y_button(match side {
            Side::Below => "Scroll down to the selected tab",
            Side::Above => "Scroll up to the selected tab",
        })
        .debug_selector(move || id.into())
        .relative()
        .occlude()
        .h(px(HEIGHT))
        .pl(px(PAD_LEFT))
        .pr(px(PAD_RIGHT))
        .rounded(px(radius))
        .when(look.glass, |this| {
            this.group(GLASS_CONTROL_GROUP)
                .shadow(glass_shadow(GlassShadowSize::Control))
                .shadow_outside_only()
                .child(stateful_glass(
                    look,
                    radius,
                    GlassStates::TILE,
                    GlassBacking::Native,
                ))
        })
        .when(!look.glass, |this| {
            this.bg(fill)
                .border(px(border::DIVIDER))
                .border_color(p.popover_border)
                .shadow(shadows(&shadow_token::POPOVER, p.dark))
                .child(crate::primitives::controls::theme_backdrop_layer(
                    radius,
                    border::DIVIDER,
                    p,
                ))
                .hover(move |style| style.bg(hover_fill))
                .active(move |style| style.bg(active_fill))
        })
        .flex()
        .items_center()
        .gap(px(ICON_GAP))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .relative()
                .when(marks.icon_dimmed(), |d| {
                    d.opacity(marks.icon_opacity(&lift))
                })
                .children(row_look::favicon_chip(&lift, ICON))
                .child(render_favicon(favicon, ICON, p)),
        )
        .child(
            div()
                .relative()
                .w(px(ARROW))
                .h(px(ARROW + 2.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    match side {
                        Side::Above => Icon::ArrowUp,
                        Side::Below => Icon::ArrowDown,
                    },
                    ARROW,
                    arrow_ink,
                )),
        )
}

pub fn reveal_offset(
    row_top: f32,
    row_height: f32,
    view_top: f32,
    view_bottom: f32,
    offset: f32,
    margin: f32,
) -> f32 {
    if row_top < view_top + margin {
        offset + (view_top + margin - row_top)
    } else if row_top + row_height > view_bottom - margin {
        offset - (row_top + row_height - (view_bottom - margin))
    } else {
        offset
    }
}

pub(crate) fn reveal(handle: &gpui::ScrollHandle, window_key: &str, tab: &TabId) {
    let Some(top) = list_motion::row_top(window_key, tab) else {
        return;
    };
    let scale = crate::scale::current();
    let view = handle.bounds();
    let offset = f32::from(handle.offset().y);
    let next = reveal_offset(
        top,
        sidebar::row_height() * scale,
        f32::from(view.origin.y),
        f32::from(view.bottom()),
        offset,
        REVEAL_MARGIN * scale,
    );
    let max = f32::from(handle.max_offset().y);
    let clamped = next.clamp(-max, 0.0);
    handle.set_offset(point(handle.offset().x, Pixels::from(clamped)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_away_only_when_wholly_outside_the_viewport() {
        assert_eq!(row_away(0., 34., 100., 400.), Some(Side::Above));
        assert_eq!(row_away(80., 34., 100., 400.), None);
        assert_eq!(row_away(400., 34., 100., 400.), Some(Side::Below));
        assert_eq!(row_away(380., 34., 100., 400.), None);
        assert_eq!(row_away(0., 34., 100., 100.), None);
    }

    #[test]
    fn revealing_scrolls_the_row_just_inside_the_margin() {
        assert_eq!(reveal_offset(50., 34., 100., 400., -200., 6.), -144.);
        assert_eq!(reveal_offset(450., 34., 100., 400., -200., 6.), -290.);
        assert_eq!(reveal_offset(200., 34., 100., 400., -200., 6.), -200.);
    }

    #[test]
    fn an_active_split_pane_is_found_by_its_split_row() {
        use ardia_state::actions::{Action, NewTab};
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let ids = ardia_state::ids::IdGen::with_launch("pill");
        let mut state =
            ardia_state::BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let window = state
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: Some("https://a.example".into()),
                    frame: None,
                },
                1,
                &ids,
            )
            .expect("opens")
            .window
            .expect("a window");
        let open = |url: &str, at: i64, state: &mut ardia_state::BrowserState| {
            state
                .apply(
                    Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(url.into()),
                            ..NewTab::default()
                        },
                    },
                    at,
                    &ids,
                )
                .expect("opens")
                .tab
                .expect("a tab")
        };
        let left = open("https://l.example", 2, &mut state);
        let right = open("https://r.example", 3, &mut state);
        let lone = open("https://x.example", 4, &mut state);
        state
            .apply(
                Action::SplitTabs {
                    tabs: vec![left.clone(), right.clone()],
                    orientation: ardia_state::model::Orientation::Horizontal,
                },
                5,
                &ids,
            )
            .expect("splits");
        let split = state.split_of(left.as_str()).expect("split").id.clone();
        let key = format!("pill-{}", window.as_str());
        assert_eq!(
            listed_row(&state, &key, &right),
            TabId::from(format!("~split:{}", split.as_str()).as_str())
        );
        assert_eq!(listed_row(&state, &key, &lone), lone);
    }

    #[test]
    fn the_pill_rises_in_and_drops_out() {
        assert_eq!(enter_progress(0.0), (0.0, 1.0));
        let (o, rest) = enter_progress(1.0);
        assert!((o - 1.0).abs() < 1e-5 && rest.abs() < 1e-5);
        assert_eq!(exit_progress(0.0).0, 1.0);
        assert_eq!(exit_progress(1.0).0, 0.0);
    }
}
