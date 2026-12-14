use std::collections::HashMap;
use std::sync::Arc;

use crate::scale::px;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId, WindowId};
use gpui::{
    AnyElement, FontWeight, IntoElement, MouseButton, ParentElement, SharedString, Styled, div,
    prelude::*,
};

use crate::content::toolbar::ink_for;
use crate::host::UiHost;
use crate::window::chrome::Chrome;
use crate::window::layout::{ChromeLayout, Rect};

pub const STRIP_HEIGHT: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarMode {
    Shown,
    Collapsed,
}

pub struct ModeInput {
    pub enabled: bool,
    pub has_page: bool,
    pub scrolled_down: bool,
    pub needs_bar: bool,
}

pub fn toolbar_mode(input: &ModeInput) -> ToolbarMode {
    if !input.enabled || !input.has_page || !input.scrolled_down || input.needs_bar {
        ToolbarMode::Shown
    } else {
        ToolbarMode::Collapsed
    }
}

pub const GLIDE: std::time::Duration = std::time::Duration::from_millis(150);
pub const PEEK_DELAY: std::time::Duration = std::time::Duration::from_millis(150);
pub const UNPEEK_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default)]
pub struct HideMotion {
    pub collapsed: bool,
    pub from: f32,
    pub start: Option<std::time::Instant>,
    pub hover_since: Option<std::time::Instant>,
    pub leave_at: Option<std::time::Instant>,
    pub peek: bool,
    pub trail: f32,
    pub drawn: Option<f32>,
}

impl HideMotion {
    pub fn progress(&self, now: std::time::Instant) -> f32 {
        let to = if self.collapsed { 1.0 } else { 0.0 };
        match self.start {
            Some(at) => {
                let t = now.saturating_duration_since(at).as_secs_f32() / GLIDE.as_secs_f32();
                self.from + (to - self.from) * crate::content::load_fill::ease_enter(t)
            }
            None => to,
        }
    }

    pub fn draw_at(&mut self, height: f32, gliding: bool) {
        self.trail = match self.drawn {
            Some(drawn) if gliding => (drawn - height).abs(),
            _ => 0.0,
        };
        self.drawn = gliding.then_some(height);
    }

    pub fn set(&mut self, collapsed: bool, now: std::time::Instant, still: bool) {
        if collapsed == self.collapsed {
            return;
        }
        self.from = self.progress(now);
        self.collapsed = collapsed;
        self.start = (!still).then_some(now);
        if !still {
            ardia_telemetry::counts::count("toolbar_glide_page_holds");
        }
        if !collapsed {
            self.peek = false;
            self.hover_since = None;
            self.leave_at = None;
        }
    }

    pub fn tick(&mut self, now: std::time::Instant) {
        if let Some(at) = self.hover_since
            && self.collapsed
            && now.saturating_duration_since(at) >= PEEK_DELAY
        {
            if !self.peek {
                ardia_telemetry::counts::count("toolbar_peeks");
            }
            self.peek = true;
            self.hover_since = None;
        }
        if let Some(at) = self.leave_at
            && now.saturating_duration_since(at) >= UNPEEK_DELAY
        {
            self.peek = false;
            self.leave_at = None;
        }
    }

    pub fn running(&self, now: std::time::Instant) -> bool {
        self.gliding(now) || self.hover_since.is_some() || self.leave_at.is_some()
    }

    pub fn gliding(&self, now: std::time::Instant) -> bool {
        self.start
            .is_some_and(|at| now.saturating_duration_since(at) < GLIDE)
    }
}

pub fn controls_fade(p: f32) -> f32 {
    let stops = [(0.0, 1.0), (0.2, 0.45), (0.4, 0.15), (0.6, 0.0), (1.0, 0.0)];
    crate::content::load_fill::stop_at(&stops, p)
}

pub fn label_fade(p: f32) -> f32 {
    crate::content::load_fill::stop_at(&[(0.0, 0.0), (0.5, 0.0), (1.0, 1.0)], p)
}

crate::window::forget::window_state! {
    static SHOWN: HashMap<WindowId, TabId>;
    static MOTION: HashMap<WindowId, HideMotion>;
}

pub fn with_motion<R>(window: &WindowId, f: impl FnOnce(&mut HideMotion) -> R) -> R {
    MOTION.with(|m| f(m.borrow_mut().entry(window.clone()).or_default()))
}

fn wants_collapse(state: &BrowserState, host: &Arc<dyn UiHost>, window: &WindowId) -> bool {
    let Some(tab) = state.active_tab(window.as_str()) else {
        return false;
    };
    let switched = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        let before = shown.insert(window.clone(), tab.id.clone());
        before.as_ref() != Some(&tab.id)
    });
    if switched {
        host.reveal_toolbar(&tab.id);
        return false;
    }
    let held = state
        .window(window.as_str())
        .is_some_and(|w| w.chrome.popover.is_some())
        || tab.live.find.open;
    toolbar_mode(&ModeInput {
        enabled: state.settings.hide_toolbar_while_scrolling
            && state.split_of(tab.id.as_str()).is_none(),
        has_page: !tab.url.is_empty(),
        scrolled_down: host.scrolled_down(&tab.id),
        needs_bar: held,
    }) == ToolbarMode::Collapsed
}

pub struct ToolbarHeight {
    pub collapsed: Option<f32>,
    pub moving: bool,
    pub page: PageGlide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageGlide {
    pub overhang: f32,
}

pub fn collapsed_height(full: f32, height: f32) -> Option<f32> {
    (height < full - 0.25).then_some(height)
}

pub fn page_glide(full: f32, height: f32, gliding: bool) -> PageGlide {
    PageGlide {
        overhang: if gliding {
            (collapsed_height(full, height).unwrap_or(full) - STRIP_HEIGHT).max(0.0)
        } else {
            0.0
        },
    }
}

pub fn held_page(page: Rect, overhang: f32) -> Rect {
    Rect::new(page.x, page.y, page.w, page.h + overhang.max(0.0))
}

pub fn toolbar_height(
    state: &BrowserState,
    host: &Arc<dyn UiHost>,
    window: &WindowId,
    layout: &ChromeLayout,
    now: std::time::Instant,
) -> ToolbarHeight {
    if layout.toolbar <= STRIP_HEIGHT {
        return ToolbarHeight {
            collapsed: None,
            moving: false,
            page: PageGlide::default(),
        };
    }
    let collapse = wants_collapse(state, host, window);
    let still = crate::sidebar::motion_clock::still();
    let (height, moving, gliding) = with_motion(window, |m| {
        m.set(collapse, now, still);
        m.tick(now);
        let gliding = m.gliding(now);
        let height = layout.toolbar + (STRIP_HEIGHT - layout.toolbar) * m.progress(now);
        m.draw_at(height, gliding);
        (height, m.running(now), gliding)
    });
    ToolbarHeight {
        collapsed: collapsed_height(layout.toolbar, height),
        moving,
        page: page_glide(layout.toolbar, height, gliding),
    }
}

pub fn collapsed_bar(
    c: &Chrome,
    tab: &Arc<Tab>,
    card: Rect,
    height: f32,
    row_height: f32,
    full: impl FnOnce() -> AnyElement,
) -> AnyElement {
    let now = crate::sidebar::motion_clock::now();
    let (p, peek, trail) = with_motion(&c.window.id, |m| (m.progress(now), m.peek, m.trail));
    let ink = ink_for(c, Some(tab));
    let host = Arc::clone(c.host);
    let reveal = tab.id.clone();
    let label = ardia_state::omnibox::url::breadcrumb_host(&tab.url);
    let enter = c.window.id.clone();
    let leave = c.window.id.clone();
    let click_window = c.window.id.clone();
    div()
        .id("toolbar-collapsed")
        .debug_selector(|| "toolbar-collapsed".into())
        .absolute()
        .left(px(card.x))
        .top(px(card.y))
        .w(px(card.w))
        .h(px(if peek { row_height } else { height }))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h(px(height + if peek { 0.0 } else { trail }))
                .rounded_t(px(c.layout.frame.radius))
                .when_some(ink.fill, |this, fill| this.bg(fill))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(crate::content::toolbar::DIVIDER))
                        .bg(ink.divider),
                ),
        )
        .children((!peek).then(|| {
            let show_incognito = p >= 0.6
                && crate::content::toolbar::incognito_cue_placement(c)
                    == crate::content::toolbar::IncognitoCuePlacement::ToolbarLeadingPane;
            div()
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h(px(STRIP_HEIGHT))
                .px(px(
                    ardia_theme::tokens::space::L + c.layout.toolbar_lights_inset()
                ))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .opacity(label_fade(p))
                .child(
                    div()
                        .id("toolbar-collapsed-label")
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .h(px(STRIP_HEIGHT))
                        .cursor_pointer()
                        .on_hover(move |hovered, window, _| {
                            with_motion(&enter, |m| {
                                if *hovered && m.collapsed {
                                    m.hover_since = Some(crate::sidebar::motion_clock::now());
                                } else {
                                    m.hover_since = None;
                                }
                            });
                            window.refresh();
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, _| {
                            with_motion(&click_window, |m| m.hover_since = None);
                            host.reveal_toolbar(&reveal);
                            window.refresh();
                        })
                        .tooltip(crate::primitives::controls::tooltip(
                            "Show Toolbar".into(),
                            c.p,
                        )),
                )
                .when(show_incognito, |this| {
                    use crate::primitives::a11y::Accessible;
                    this.child(
                        div()
                            .id("auto-hide-incognito")
                            .a11y(crate::primitives::a11y::Role::Group, "Incognito")
                            .debug_selector(|| "auto-hide-incognito".into())
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(crate::primitives::controls::tooltip(
                                "Incognito".into(),
                                c.p,
                            ))
                            .child(crate::primitives::icons::icon(
                                crate::primitives::icons::Icon::Incognito,
                                11.,
                                ink.secondary,
                            )),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(crate::primitives::tokens::type_size::caption()))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink.secondary)
                        .child(SharedString::from(label)),
                )
        }))
        .when(peek || p < 0.6, |this| {
            this.child(
                div()
                    .id("toolbar-peek")
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h_full()
                    .when_else(
                        peek,
                        |this| {
                            this.rounded_t(px(c.layout.frame.radius))
                                .bg(ink.fill.unwrap_or_else(|| c.p.card.alpha(1.0)))
                                .occlude()
                                .on_hover(move |hovered, window, _| {
                                    with_motion(&leave, |m| {
                                        if m.peek {
                                            m.leave_at =
                                                (!*hovered).then(crate::sidebar::motion_clock::now);
                                        }
                                    });
                                    window.refresh();
                                })
                        },
                        |this| this.opacity(controls_fade(p)).overflow_hidden(),
                    )
                    .child(full()),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsing_glides_and_hover_peeks_after_a_beat() {
        let now = std::time::Instant::now();
        let mut m = HideMotion::default();
        m.set(true, now, false);
        assert_eq!(m.progress(now), 0.0);
        assert_eq!(m.progress(now + GLIDE), 1.0);
        assert!((controls_fade(0.2) - 0.45).abs() < 1e-6);
        assert_eq!(label_fade(0.5), 0.0);
        m.hover_since = Some(now);
        m.tick(now + PEEK_DELAY / 2);
        assert!(!m.peek);
        m.tick(now + PEEK_DELAY);
        assert!(m.peek);
        m.leave_at = Some(now);
        m.tick(now + UNPEEK_DELAY);
        assert!(!m.peek);
        m.set(false, now, true);
        assert_eq!(m.progress(now), 0.0);
    }

    #[test]
    fn the_page_is_held_at_its_collapsed_height_while_the_toolbar_glides() {
        let page = Rect::new(10.0, 52.0, 800.0, 600.0);
        assert_eq!(page_glide(52.0, 52.0, false), PageGlide::default());
        assert_eq!(
            held_page(page, page_glide(52.0, STRIP_HEIGHT, true).overhang),
            page
        );
        assert_eq!(
            held_page(page, page_glide(52.0, 36.0, true).overhang),
            Rect::new(10.0, 52.0, 800.0, 616.0)
        );
        let now = std::time::Instant::now();
        let mut m = HideMotion::default();
        m.set(true, now, false);
        assert!(m.gliding(now));
        assert!(!m.gliding(now + GLIDE));
        m.hover_since = Some(now + GLIDE);
        assert!(m.running(now + GLIDE) && !m.gliding(now + GLIDE));
        let mut still = HideMotion::default();
        still.set(true, now, true);
        assert!(!still.gliding(now));
    }

    #[test]
    fn the_held_page_is_one_height_at_every_point_of_the_glide() {
        let (full, card) = (52.0, 800.0);
        for step in 0..=3200 {
            let height = STRIP_HEIGHT + (full - STRIP_HEIGHT) * step as f32 / 3200.0;
            let toolbar = collapsed_height(full, height).unwrap_or(full);
            let held = card - toolbar + page_glide(full, height, true).overhang;
            assert_eq!(held, card - STRIP_HEIGHT, "toolbar at {height}");
        }
    }

    #[test]
    fn the_gliding_bar_reaches_down_by_its_last_step() {
        let mut m = HideMotion::default();
        m.draw_at(52.0, true);
        assert_eq!(m.trail, 0.0);
        m.draw_at(43.0, true);
        assert_eq!(m.trail, 9.0);
        m.draw_at(38.0, true);
        assert_eq!(m.trail, 5.0);
        m.draw_at(45.0, true);
        assert_eq!(m.trail, 7.0);
        m.draw_at(20.0, false);
        assert_eq!(m.trail, 0.0);
        m.draw_at(43.0, true);
        assert_eq!(m.trail, 0.0);
    }

    #[test]
    fn the_toolbar_only_collapses_on_a_scrolled_page_nobody_needs_it_for() {
        let base = ModeInput {
            enabled: true,
            has_page: true,
            scrolled_down: true,
            needs_bar: false,
        };
        assert_eq!(toolbar_mode(&base), ToolbarMode::Collapsed);
        assert_eq!(
            toolbar_mode(&ModeInput {
                enabled: false,
                ..base
            }),
            ToolbarMode::Shown
        );
        assert_eq!(
            toolbar_mode(&ModeInput {
                has_page: false,
                ..base
            }),
            ToolbarMode::Shown
        );
        assert_eq!(
            toolbar_mode(&ModeInput {
                scrolled_down: false,
                ..base
            }),
            ToolbarMode::Shown
        );
        assert_eq!(
            toolbar_mode(&ModeInput {
                needs_bar: true,
                ..base
            }),
            ToolbarMode::Shown
        );
    }
}
