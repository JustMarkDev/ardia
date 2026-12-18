use super::*;
use gpui::{Size, point, px, size};

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Option<Bounds<Pixels>> {
    Some(Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
}

#[test]
fn only_non_empty_bounds_on_screen_keep_a_tab_awake() {
    let screen: Size<Pixels> = size(px(800.), px(600.));
    assert!(on_screen(bounds(10., 10., 300., 200.), screen));
    assert!(on_screen(bounds(-100., -100., 150., 150.), screen));
    assert!(!on_screen(None, screen));
    assert!(!on_screen(bounds(10., 10., 0., 200.), screen));
    assert!(!on_screen(bounds(10., 10., 300., 0.5), screen));
    assert!(!on_screen(bounds(900., 10., 300., 200.), screen));
    assert!(!on_screen(bounds(10., -500., 300., 200.), screen));
    assert!(!on_screen(bounds(f32::NAN, 0., 10., 10.), screen));
}

#[test]
fn a_window_mounts_at_most_the_cap_of_viewports() {
    let window = gpui::WindowId::from(7_000_001);
    let tabs: Vec<TabId> = (0..MAX_VIEWPORTS_PER_WINDOW + 4)
        .map(|n| TabId::new(format!("cap-{n}")))
        .collect();
    open(window);
    begin_frame(window, tabs.clone(), Vec::new(), gpui::black(), false);
    let placed: Vec<bool> = tabs
        .iter()
        .map(|tab| matches!(place(window, tab, 0.), Placement::Live { .. }))
        .collect();
    assert_eq!(
        placed.iter().filter(|live| **live).count(),
        MAX_VIEWPORTS_PER_WINDOW
    );
    assert!(placed[..MAX_VIEWPORTS_PER_WINDOW].iter().all(|live| *live));
    let frame = begin_frame(window, tabs.clone(), Vec::new(), gpui::black(), false);
    assert_eq!(frame.mounted.len(), MAX_VIEWPORTS_PER_WINDOW);
    let report = report(window);
    assert_eq!(report.capped, 4);
    for tab in &tabs[..MAX_VIEWPORTS_PER_WINDOW] {
        let _ = place(window, tab, 0.);
    }
    redeclare(window, &tabs[MAX_VIEWPORTS_PER_WINDOW + 1], 0.);
    let after = begin_frame(window, tabs, Vec::new(), gpui::black(), false);
    assert_eq!(
        after.mounted.len(),
        MAX_VIEWPORTS_PER_WINDOW,
        "a reused part can't grow past the cap"
    );
    forget(window);
}

#[test]
fn awake_tabs_need_measured_on_screen_bounds() {
    let window = gpui::WindowId::from(7_000_002);
    let shown = TabId::new("shown");
    let hidden = TabId::new("hidden");
    open(window);
    begin_frame(
        window,
        vec![shown.clone(), hidden.clone()],
        Vec::new(),
        gpui::black(),
        false,
    );
    let _ = place(window, &shown, 0.);
    let _ = place(window, &hidden, 0.);
    let everywhere = bounds(0., 0., 800., 600.).unwrap();
    record_bounds(
        window,
        &shown,
        bounds(0., 0., 400., 300.).unwrap(),
        everywhere,
    );
    record_bounds(window, &hidden, bounds(0., 0., 0., 0.).unwrap(), everywhere);
    let screen = size(px(800.), px(600.));
    assert_eq!(awake(window, &[shown.clone(), hidden], screen), vec![shown]);
    forget(window);
}

#[test]
fn a_viewport_scrolled_out_of_its_clip_sleeps_but_keeps_its_layout() {
    let window = gpui::WindowId::from(7_000_003);
    let clipped = TabId::new("clipped");
    let peeking = TabId::new("peeking");
    open(window);
    begin_frame(
        window,
        vec![clipped.clone(), peeking.clone()],
        Vec::new(),
        gpui::black(),
        false,
    );
    let _ = place(window, &clipped, 0.);
    let _ = place(window, &peeking, 0.);
    let scroller = bounds(0., 100., 400., 200.).unwrap();
    let below = bounds(0., 400., 400., 150.).unwrap();
    let half = bounds(0., 250., 400., 150.).unwrap();
    assert!(record_bounds(window, &clipped, below, scroller));
    assert!(record_bounds(window, &peeking, half, scroller));
    let screen = size(px(800.), px(600.));
    assert!(
        on_screen(Some(below), screen),
        "the window alone would keep it awake"
    );
    assert_eq!(
        awake(window, &[clipped.clone(), peeking.clone()], screen),
        vec![peeking],
        "only a viewport some of whose pixels the clip shows stays awake"
    );
    assert_eq!(
        measured(window, &clipped),
        Some(below),
        "layout keeps the full bounds"
    );
    let shown = shown_part(half, scroller);
    assert_eq!(f32::from(shown.size.height), 50.);
    assert!(!on_screen(Some(shown_part(below, scroller)), screen));
    forget(window);
}

#[test]
fn place_caps_live_mounts_per_window() {
    let window = gpui::WindowId::from(9101u64);
    let tabs: Vec<TabId> = (0..(MAX_VIEWPORTS_PER_WINDOW + 4))
        .map(|ix| TabId::new(format!("tab-{ix}")))
        .collect();
    open(window);
    let _ = begin_frame(
        window,
        tabs.iter().cloned(),
        Vec::new(),
        gpui::hsla(0.0, 0.0, 0.0, 1.0),
        false,
    );
    let mut live = 0;
    let mut capped = 0;
    for tab in &tabs {
        match place(window, tab, 0.0) {
            Placement::Live { .. } => live += 1,
            Placement::Capped => capped += 1,
            Placement::Duplicate | Placement::Foreign => {
                panic!("distinct allowed tabs should be live or capped")
            }
        }
    }
    assert_eq!(live, MAX_VIEWPORTS_PER_WINDOW);
    assert_eq!(capped, 4);
    let extra = TabId::new(format!("tab-{}", MAX_VIEWPORTS_PER_WINDOW + 1));
    redeclare(window, &extra, 0.0);
    let frame = begin_frame(
        window,
        tabs.iter().cloned(),
        Vec::new(),
        gpui::hsla(0.0, 0.0, 0.0, 1.0),
        false,
    );
    assert_eq!(frame.mounted.len(), MAX_VIEWPORTS_PER_WINDOW);
    assert_eq!(report(window).capped, 4);
    forget(window);
}

#[test]
fn a_viewport_scrolled_above_its_clip_anchors_overlays_to_its_visible_top() {
    let window = gpui::WindowId::from(7_000_004);
    let tab = TabId::new("scrolled-up");
    open(window);
    begin_frame(window, vec![tab.clone()], Vec::new(), gpui::black(), false);
    let _ = place(window, &tab, 0.);
    let scroller = bounds(0., 40., 400., 500.).unwrap();
    let scrolled_up = bounds(0., -120., 400., 300.).unwrap();
    assert!(record_bounds(window, &tab, scrolled_up, scroller));
    let pane = shown_rect(window, &tab).expect("a visible viewport has a shown rect");
    assert_eq!((pane.x, pane.y, pane.w, pane.h), (0., 40., 400., 140.));
    forget(window);
}
