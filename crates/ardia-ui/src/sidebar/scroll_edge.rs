use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::scale::px;
use crate::sidebar::hover_card::Fade;
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, App, ElementId, Hsla, IntoElement, RenderOnce, ScrollHandle, SharedString, Styled,
    Window, div, prelude::*,
};

use crate::window::chrome::Chrome;
use crate::window::layout::ChromeLayout;
use ardia_state::model::EffectiveLayout;

pub const EDGE_INSET: f32 = 1.0;
pub const EDGE_FADE: Duration = Duration::from_millis(ardia_theme::motion::SCROLL_EDGE_FADE_MS);
pub const SCROLLED_PAST: f32 = 0.5;

pub fn scrolled_past_top(offset: f32) -> bool {
    offset >= SCROLLED_PAST
}

pub fn hidden_below(offset: f32, viewport: f32, content: f32) -> bool {
    viewport > 0.0 && offset + viewport < content - 1.0
}

pub fn toolbar_edge_lift(header: f32, card_top: f32, toolbar: f32) -> f32 {
    let sidebar_line =
        header + (sidebar::PINNED_TOP - sidebar::HEADER) - EDGE_INSET - sidebar::SCROLL_EDGE_LINE;
    let toolbar_line = card_top + toolbar - sidebar::SCROLL_EDGE_LINE;
    (sidebar_line - toolbar_line).max(0.0)
}

pub fn list_edge_lift(layout: &ChromeLayout, full_toolbar_row: f32) -> f32 {
    if layout.layout != EffectiveLayout::Sidebar || layout.toolbar <= 0.0 {
        return 0.0;
    }
    toolbar_edge_lift(
        layout.header,
        layout.card.y,
        layout.toolbar.max(full_toolbar_row),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    pub offset: f32,
    pub viewport: f32,
    pub content: f32,
}

pub fn span_of(handle: &ScrollHandle) -> Span {
    let viewport = crate::scale::points(handle.bounds().size.height);
    let max = crate::scale::points(handle.max_offset().y);
    Span {
        offset: -crate::scale::points(handle.offset().y),
        viewport,
        content: viewport + max,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EdgeFade {
    shown: bool,
    fade: Fade,
}

impl EdgeFade {
    pub fn new(shown: bool, now: Instant, still: bool) -> Self {
        let to = if shown { 1.0 } else { 0.0 };
        Self {
            shown,
            fade: Fade::over(
                0.0,
                to,
                now,
                still,
                ardia_theme::motion::SCROLL_EDGE_FADE_MS,
            ),
        }
    }

    pub fn alpha(&self, now: Instant, still: bool) -> f32 {
        self.fade.alpha(now, still)
    }

    pub fn running(&self, now: Instant, still: bool) -> bool {
        self.fade.running(now, still)
    }

    pub fn set_shown(&mut self, shown: bool, now: Instant, still: bool) {
        if self.shown == shown {
            return;
        }
        let to = if shown { 1.0 } else { 0.0 };
        self.shown = shown;
        self.fade = Fade::over(
            self.alpha(now, still),
            to,
            now,
            still,
            ardia_theme::motion::SCROLL_EDGE_FADE_MS,
        );
    }
}

crate::window::forget::window_state! {
    static HANDLES: HashMap<String, ScrollHandle>;
    static EDGES: HashMap<String, EdgeFade> where edge_of;
}

fn edge_of(key: &str, window: &str) -> bool {
    crate::window::forget::owns_after(key, "edge-top:", window)
        || crate::window::forget::owns_after(key, "edge-bottom:", window)
}

pub fn handle(key: &str) -> ScrollHandle {
    HANDLES.with_borrow_mut(|handles| {
        if let Some(handle) = handles.get(key) {
            return handle.clone();
        }
        let handle = ScrollHandle::default();
        handles.insert(key.to_owned(), handle.clone());
        handle
    })
}

fn has_edge(key: &str, shown: bool) -> bool {
    shown || EDGES.with(|edges| edges.borrow().contains_key(key))
}

#[derive(IntoElement)]
struct ScrollEdgeLine {
    key: String,
    shown: bool,
    color: Hsla,
}

impl RenderOnce for ScrollEdgeLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = crate::sidebar::motion_clock::now_in(cx);
        let still = crate::sidebar::motion_clock::still();
        let (alpha, running) = EDGES.with(|edges| {
            let mut edges = edges.borrow_mut();
            let entry = edges
                .entry(self.key.clone())
                .or_insert_with(|| EdgeFade::new(self.shown, now, still));
            entry.set_shown(self.shown, now, still);
            (entry.alpha(now, still), entry.running(now, still))
        });
        if running {
            window.request_animation_frame();
        }
        div()
            .id(ElementId::Name(SharedString::from(self.key)))
            .h(px(sidebar::SCROLL_EDGE_LINE))
            .w_full()
            .bg(self.color)
            .opacity(alpha)
    }
}

pub(super) fn edge_slot(line: Option<AnyElement>, top: f32) -> AnyElement {
    div()
        .flex_none()
        .h_0()
        .relative()
        .children(line.map(|line| {
            div()
                .absolute()
                .left(px(-sidebar::INSET))
                .right(px(-sidebar::INSET))
                .top(px(top))
                .child(line)
        }))
        .into_any_element()
}

pub fn edge_line(c: &Chrome, key: String, shown: bool) -> Option<AnyElement> {
    if !has_edge(&key, shown) {
        return None;
    }
    Some(
        ScrollEdgeLine {
            key,
            shown,
            color: c.p.divider,
        }
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_edge_shows_once_scrolled_half_a_point() {
        assert!(!scrolled_past_top(0.0));
        assert!(!scrolled_past_top(0.4));
        assert!(scrolled_past_top(0.5));
    }

    #[test]
    fn the_bottom_edge_shows_while_rows_hide_below() {
        assert!(hidden_below(0.0, 300.0, 600.0));
        assert!(!hidden_below(300.0, 300.0, 600.0));
        assert!(!hidden_below(299.5, 300.0, 600.0));
        assert!(!hidden_below(0.0, 0.0, 600.0));
    }

    #[test]
    fn the_edge_lifts_to_the_toolbar_line_when_lower() {
        assert_eq!(toolbar_edge_lift(46.0, 9.0, 44.0), 0.0);
        assert_eq!(toolbar_edge_lift(46.0, 6.0, 40.0), 7.0);
    }
}
