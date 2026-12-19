use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::WindowId;
use ardia_telemetry::consent::Consent;

pub const NEW_SCROLL_GAP: Duration = Duration::from_millis(250);
pub const SCROLL_STALL: Duration = Duration::from_millis(34);
pub const PICK_AFTER_SCROLL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollStep {
    Began,
    Stalled,
    Continued,
}

pub fn scroll_step(gap: Option<Duration>) -> ScrollStep {
    match gap {
        Some(gap) if gap <= SCROLL_STALL => ScrollStep::Continued,
        Some(gap) if gap <= NEW_SCROLL_GAP => ScrollStep::Stalled,
        _ => ScrollStep::Began,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StripShape {
    pub compact: bool,
    pub readable: bool,
    pub overflowing: bool,
    pub tabs: usize,
    pub titled: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeCounts {
    pub compact: bool,
    pub readable: bool,
    pub most_tabs: Option<usize>,
    pub most_titled: Option<usize>,
}

pub fn shape_counts(before: Option<StripShape>, now: StripShape) -> ShapeCounts {
    let changed =
        |same: fn(&StripShape, &StripShape) -> bool| before.is_none_or(|b| !same(&b, &now));
    ShapeCounts {
        compact: now.compact && changed(|a, b| a.compact == b.compact),
        readable: now.readable && changed(|a, b| a.readable == b.readable),
        most_tabs: (now.overflowing
            && changed(|a, b| a.overflowing == b.overflowing && a.tabs == b.tabs))
        .then_some(now.tabs),
        most_titled: (now.titled > 0 && changed(|a, b| a.titled == b.titled)).then_some(now.titled),
    }
}

#[derive(Default)]
struct StripTally {
    scrolled: Option<(Instant, Option<Consent>)>,
    shape: Option<StripShape>,
}

thread_local! {
    static TALLIES: RefCell<HashMap<WindowId, StripTally>> = RefCell::new(HashMap::new());
}

fn with<R>(window: &WindowId, f: impl FnOnce(&mut StripTally) -> R) -> R {
    TALLIES.with(|t| f(t.borrow_mut().entry(window.clone()).or_default()))
}

pub fn forget(window: &WindowId) {
    TALLIES.with(|t| t.borrow_mut().remove(window));
}

pub fn note_shape(window: &WindowId, shape: StripShape) {
    let before = with(window, |t| t.shape.replace(shape));
    if before == Some(shape) {
        return;
    }
    let counts = shape_counts(before, shape);
    if counts.compact {
        ardia_telemetry::counts::count("tab_strip_compact_layouts");
    }
    if counts.readable {
        ardia_telemetry::counts::count("tab_strip_readable_layouts");
    }
    if let Some(tabs) = counts.most_tabs {
        ardia_telemetry::counts::raise("tab_strip_most_tabs", tabs as u64);
    }
    if let Some(titled) = counts.most_titled {
        ardia_telemetry::counts::raise("tab_strip_most_titled_tabs", titled as u64);
    }
}

pub fn note_scrolled(window: &WindowId, at: Instant) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    if consent.is_none() {
        return;
    }
    let gap = with(window, |t| {
        let gap = t
            .scrolled
            .as_ref()
            .filter(|(_, during)| *during == consent)
            .map(|(when, _)| at.saturating_duration_since(*when));
        t.scrolled = Some((at, consent.clone()));
        gap
    });
    match scroll_step(gap) {
        ScrollStep::Began => {
            ardia_telemetry::counts::add_for(consent.as_ref(), "tab_strip_scrolls", 1)
        }
        ScrollStep::Stalled => {
            ardia_telemetry::counts::add_for(consent.as_ref(), "tab_strip_scroll_stalls", 1)
        }
        ScrollStep::Continued => {}
    }
}

pub fn note_pick(window: &WindowId, at: Instant) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    ardia_telemetry::counts::add_for(consent.as_ref(), "tab_strip_picks", 1);
    let after_scroll = with(window, |t| {
        t.scrolled.as_ref().is_some_and(|(when, during)| {
            *during == consent && at.saturating_duration_since(*when) < PICK_AFTER_SCROLL
        })
    });
    if after_scroll {
        ardia_telemetry::counts::add_for(consent.as_ref(), "tab_strip_picks_after_scroll", 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(
        compact: bool,
        readable: bool,
        overflowing: bool,
        tabs: usize,
        titled: usize,
    ) -> StripShape {
        StripShape {
            compact,
            readable,
            overflowing,
            tabs,
            titled,
        }
    }

    #[test]
    fn scroll_events_split_into_new_scrolls_stalls_and_continuations() {
        assert_eq!(scroll_step(None), ScrollStep::Began);
        assert_eq!(
            scroll_step(Some(Duration::from_millis(16))),
            ScrollStep::Continued
        );
        assert_eq!(scroll_step(Some(SCROLL_STALL)), ScrollStep::Continued);
        assert_eq!(
            scroll_step(Some(Duration::from_millis(80))),
            ScrollStep::Stalled
        );
        assert_eq!(scroll_step(Some(NEW_SCROLL_GAP)), ScrollStep::Stalled);
        assert_eq!(
            scroll_step(Some(Duration::from_millis(400))),
            ScrollStep::Began
        );
    }

    #[test]
    fn strip_shapes_count_only_when_a_layout_turns_on_or_a_maximum_moves() {
        let first = shape_counts(None, shape(true, false, true, 40, 12));
        assert_eq!(
            first,
            ShapeCounts {
                compact: true,
                readable: false,
                most_tabs: Some(40),
                most_titled: Some(12),
            }
        );
        let same = shape(true, false, true, 40, 12);
        assert_eq!(shape_counts(Some(same), same), ShapeCounts::default());
        let more = shape_counts(Some(same), shape(true, false, true, 41, 12));
        assert_eq!(more.most_tabs, Some(41));
        assert!(!more.compact && more.most_titled.is_none());
        let roomy = shape_counts(Some(same), shape(false, true, false, 39, 0));
        assert_eq!(
            roomy,
            ShapeCounts {
                compact: false,
                readable: true,
                most_tabs: None,
                most_titled: None,
            }
        );
        let back = shape_counts(Some(shape(false, true, false, 39, 0)), same);
        assert!(back.compact && !back.readable);
    }

    #[test]
    fn scrolls_stalls_and_picks_after_a_scroll_are_counted_per_strip() {
        let sharing = crate::tests::sharing::on("strip-counts-scrolls");
        let window = WindowId::new("strip-counts-scrolls");
        let other = WindowId::new("strip-counts-scrolls-other");
        let start = Instant::now();
        note_pick(&window, start);
        for ms in [0, 16, 32, 120, 136, 600, 616] {
            note_scrolled(&window, start + Duration::from_millis(ms));
        }
        note_pick(&window, start + Duration::from_secs(5));
        note_pick(&other, start + Duration::from_secs(5));
        note_pick(&window, start + Duration::from_secs(11));
        note_shape(&window, shape(true, false, true, 30, 30));
        note_shape(&window, shape(true, false, true, 30, 30));
        note_shape(&window, shape(true, false, true, 32, 31));
        note_shape(&window, shape(false, true, false, 20, 0));
        forget(&window);
        forget(&other);
        let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("tab_strip_scrolls"), 2, "{counts:?}");
        assert_eq!(field("tab_strip_scroll_stalls"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_picks"), 4, "{counts:?}");
        assert_eq!(field("tab_strip_picks_after_scroll"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_compact_layouts"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_readable_layouts"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_most_tabs"), 32, "{counts:?}");
        assert_eq!(field("tab_strip_most_titled_tabs"), 31, "{counts:?}");
    }

    #[test]
    fn nothing_about_scrolls_is_kept_while_sharing_is_off() {
        let _scope = ardia_telemetry::scope::isolated();
        let window = WindowId::new("strip-counts-off");
        note_scrolled(&window, Instant::now());
        assert!(with(&window, |t| t.scrolled.is_none()));
        forget(&window);
    }
}
