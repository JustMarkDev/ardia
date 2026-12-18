use ardia_state::{Action, ProfileId, TabId};
use gpui::{Bounds, Modifiers, Pixels, Quad, TestAppContext};

use super::support::{Browser, InWindow, MacGlass, profile_of, row_selector, swipe_event};

struct TwoProfiles {
    browser: Browser,
    home_active: TabId,
    home_idle: TabId,
    work_active: TabId,
    work_idle: TabId,
}

fn two_profiles(cx: &mut TestAppContext) -> TwoProfiles {
    let browser = Browser::open(cx);
    let home = browser.profile();
    let home_idle = browser.new_tab(cx, "https://home-idle.test/");
    let home_active = browser.new_tab(cx, "https://home-active.test/");
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work: ProfileId = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    let work_idle = browser.new_tab(cx, "https://work-idle.test/");
    let work_active = browser.new_tab(cx, "https://work-active.test/");
    browser.switch_profile(cx, &home);
    browser.redraw(cx);
    browser.settle_rows(cx);
    TwoProfiles {
        browser,
        home_active,
        home_idle,
        work_active,
        work_idle,
    }
}

fn hold_mid_swipe(browser: &Browser, cx: &mut TestAppContext) {
    let sidebar = browser.drawn(cx, "sidebar");
    let at = sidebar.center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..8 {
        visual.simulate_event(swipe_event(at, -30.0, gpui::ScrollPhase::Changed));
    }
    visual.run_until_parked();
    browser.redraw(cx);
    let window = browser.window.as_str().to_owned();
    let position = crate::sidebar::pager::with_pager(&window, |pager| {
        assert!(pager.tracking(), "the swipe is held mid-gesture");
        pager.position(crate::sidebar::motion_clock::now())
    });
    assert!(position > 0.2 && position < 0.8, "{position}");
}

fn frame(browser: &Browser, cx: &mut TestAppContext) -> (Vec<Quad>, f32) {
    let visual = browser.visual(cx);
    visual.run_until_parked();
    browser.update(cx, |_, window, _| {
        (window.painted_quads(), window.scale_factor())
    })
}

fn fill_of(quads: &[Quad], row: Bounds<Pixels>, scale: f32) -> Option<Quad> {
    let near = |a: gpui::ScaledPixels, b: Pixels| (a.0 / scale - f32::from(b)).abs() < 0.75;
    quads.iter().copied().find(|quad| {
        near(quad.bounds.origin.x, row.origin.x)
            && near(quad.bounds.origin.y, row.origin.y)
            && near(quad.bounds.size.width, row.size.width)
            && near(quad.bounds.size.height, row.size.height)
            && quad.background.as_solid().is_some_and(|fill| fill.a > 0.15)
    })
}

#[gpui::test]
fn a_press_lets_go_of_a_swipe_whose_lift_never_reached_the_window(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let s = two_profiles(cx);
    hold_mid_swipe(&s.browser, cx);
    let window = s.browser.window.as_str().to_owned();
    let page = s.browser.drawn(cx, "page").center();
    s.browser.click_at(cx, page);
    assert!(
        !crate::sidebar::pager::with_pager(&window, |pager| pager.engaged()),
        "a press ends a swipe whose lift went to another view"
    );
    s.browser.settle_rows(cx);
    assert!(!crate::sidebar::pager::paging(&window));
    assert_eq!(
        crate::sidebar::pager::with_pager(&window, |pager| {
            pager.position(crate::sidebar::motion_clock::now())
        }),
        0.0
    );
    s.browser.click(cx, row_selector(&s.home_idle));
    assert_eq!(s.browser.active(), s.home_idle);
}

#[gpui::test]
fn each_page_keeps_its_own_selected_row_lit_through_a_swipe(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    hold_mid_swipe(&s.browser, cx);
    let rows: Vec<_> = [&s.home_active, &s.home_idle, &s.work_active, &s.work_idle]
        .into_iter()
        .map(|tab| {
            s.browser
                .bounds(cx, row_selector(tab))
                .unwrap_or_else(|| panic!("{tab:?} is laid out mid-swipe"))
        })
        .collect();
    let (quads, scale) = frame(&s.browser, cx);
    assert!(
        fill_of(&quads, rows[0], scale).is_some(),
        "the outgoing page keeps its selected row"
    );
    assert!(fill_of(&quads, rows[1], scale).is_none());
    assert!(
        fill_of(&quads, rows[2], scale).is_some(),
        "the incoming page shows its own selected row"
    );
    assert!(fill_of(&quads, rows[3], scale).is_none());
}

struct SteppedClock;

impl Drop for SteppedClock {
    fn drop(&mut self) {
        crate::sidebar::motion_clock::run_freely();
    }
}

fn top_apps_over_a_collapsed_pinned_row(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
    for host in ["mail", "x", "music"] {
        let tile = browser.new_tab(cx, &format!("https://{host}.test/"));
        browser.set_pin(cx, &tile, Some(ardia_state::model::TabPin::TILE));
    }
    let selected = browser.new_tab(cx, "https://video.test/");
    browser.set_pin(cx, &selected, Some(ardia_state::model::TabPin::Row));
    let home = browser.profile();
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: home.clone(),
            patch: ardia_state::ProfilePatch {
                pinned_collapsed: Some(true),
                ..ardia_state::ProfilePatch::default()
            },
        },
    );
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    browser.switch_profile(cx, &home);
    browser.activate_tab(cx, &selected);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, selected)
}

#[gpui::test]
fn the_selected_row_pill_stays_away_while_a_page_redraws_mid_swipe(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let (browser, selected) = top_apps_over_a_collapsed_pinned_row(cx);
    let row = browser.drawn(cx, row_selector(&selected));
    let list = browser.drawn(cx, "sidebar-list");
    assert!(
        row.top() >= list.top() && row.bottom() <= list.bottom(),
        "the selected row {row:?} shows inside its list {list:?}"
    );
    hold_mid_swipe(&browser, cx);
    let frame = std::time::Duration::from_millis(16);
    let mut shown = 0;
    for at in 0..40 {
        browser.update_page(
            cx,
            &selected,
            ardia_state::PageUpdate {
                title: Some(format!("({at}) Video")),
                ..ardia_state::PageUpdate::default()
            },
        );
        crate::sidebar::motion_clock::advance(frame);
        cx.executor().advance_clock(frame);
        browser.update(cx, |_, window, cx| {
            window.refresh();
            window.simulate_next_frame(cx)
        });
        let mut visual = browser.visual(cx);
        visual.run_until_parked();
        if visual.debug_bounds("selected-row-pill").is_some() {
            shown += 1;
        }
    }
    assert_eq!(
        shown, 0,
        "the pill showed on {shown} of 40 frames mid-swipe"
    );
}

#[gpui::test]
fn a_selected_rows_glow_crosses_the_seam_between_swiping_pages(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    let state = s.browser.state();
    let window = state.window(s.browser.window.as_str()).expect("window");
    let home = window.profile_id.clone();
    let work = state
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("work");
    hold_mid_swipe(&s.browser, cx);
    let outgoing = s.browser.drawn(cx, row_selector(&s.home_active));
    let incoming = s.browser.drawn(cx, row_selector(&s.work_active));
    frame(&s.browser, cx);
    let clip_of = |profile: &ProfileId| {
        crate::sidebar::scroll_edge::handle(&format!("{}:{profile}", s.browser.window)).bounds()
    };
    let (out_clip, in_clip) = (clip_of(&home), clip_of(&work));
    let inset = ardia_theme::layout::sidebar::INSET;
    let seam = f32::from(incoming.origin.x) - inset;
    assert!((f32::from(outgoing.right()) + inset - seam).abs() < 0.5);
    let room = crate::sidebar::GLOW_ROOM;
    assert!(
        f32::from(out_clip.right()) >= seam + room - 0.5,
        "the outgoing page clips its glow at {:?}, the seam is at {seam}",
        out_clip.right()
    );
    assert!(
        f32::from(in_clip.left()) <= seam - room + 0.5,
        "the incoming page clips its glow at {:?}, the seam is at {seam}",
        in_clip.left()
    );
    assert!(
        (f32::from(out_clip.size.width) - f32::from(in_clip.size.width)).abs() < 0.5
            && (f32::from(in_clip.left()) - (seam - room)).abs() < 0.5,
        "both pages lay out the same list, offset by one page"
    );
}

fn themed(mode: &str) -> std::sync::Arc<ardia_theme::ProfileTheme> {
    std::sync::Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 5, "grain": 1, "intensity": 0.8, "mode": mode, "texture": "grain", "translucency": 1,
            "stops": [
                {"color": {"a": 1, "b": 0.31, "g": 0.65, "r": 0.89}, "x": 0.79, "y": 0.71},
                {"color": {"a": 1, "b": 0.53, "g": 0.30, "r": 0.90}, "x": 0.84, "y": 0.35}
            ]
        }))
        .expect("a profile theme"),
    )
}

fn set_theme(browser: &Browser, cx: &mut TestAppContext, profile: &ProfileId, mode: &str) {
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: profile.clone(),
            patch: ardia_state::actions::ProfilePatch {
                theme: Some(Some(themed(mode))),
                ..Default::default()
            },
        },
    );
}

fn selected_fill(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Hsla {
    let row = browser
        .bounds(cx, row_selector(tab))
        .unwrap_or_else(|| panic!("{tab:?} is laid out"));
    let (quads, scale) = frame(browser, cx);
    fill_of(&quads, row, scale)
        .and_then(|quad| quad.background.as_solid())
        .unwrap_or_else(|| panic!("{tab:?} has a selected fill"))
}

fn same_colour(a: gpui::Hsla, b: gpui::Hsla) -> bool {
    (a.h - b.h).abs() < 0.01
        && (a.s - b.s).abs() < 0.01
        && (a.l - b.l).abs() < 0.01
        && (a.a - b.a).abs() < 0.01
}

#[gpui::test]
fn the_other_page_draws_its_selected_row_in_its_own_profiles_colours(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    let state = s.browser.state();
    let home = state
        .window(s.browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let work = state
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("work");
    s.browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("spacesFollowAppearance", false),
            from_sync: false,
        },
    );
    set_theme(&s.browser, cx, &home, "light");
    set_theme(&s.browser, cx, &work, "dark");
    let switch = |profile: &ProfileId, cx: &mut TestAppContext| {
        s.browser.switch_profile(cx, profile);
        s.browser.redraw(cx);
        s.browser.settle_rows(cx);
    };
    switch(&work, cx);
    let work_rest = selected_fill(&s.browser, cx, &s.work_active);
    switch(&home, cx);
    let home_rest = selected_fill(&s.browser, cx, &s.home_active);
    assert!(
        !same_colour(work_rest, home_rest),
        "the two profiles' selected rows differ at rest: {work_rest:?} vs {home_rest:?}"
    );
    hold_mid_swipe(&s.browser, cx);
    let home_mid = selected_fill(&s.browser, cx, &s.home_active);
    let work_mid = selected_fill(&s.browser, cx, &s.work_active);
    assert!(
        same_colour(home_mid, home_rest),
        "the outgoing page keeps its own colour: {home_mid:?} vs {home_rest:?}"
    );
    assert!(
        same_colour(work_mid, work_rest),
        "the incoming page draws in its own profile's colour: {work_mid:?} vs {work_rest:?}"
    );
}

fn top_strip_profiles(cx: &mut TestAppContext, extra_tabs: usize) -> (Browser, ProfileId) {
    let s = two_profiles(cx);
    let browser = s.browser;
    for i in 0..extra_tabs {
        browser.new_tab(cx, &format!("https://more{i}.test/"));
    }
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.redraw(cx);
    let home = browser.profile();
    (browser, home)
}

fn swipe_over_strip(
    browser: &Browser,
    cx: &mut TestAppContext,
    dx: f32,
    lift: gpui::ScrollPhase,
) -> usize {
    let before = space_switches();
    let strip = browser.drawn(cx, "tab-strip");
    let at = strip.center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..12 {
        visual.simulate_event(swipe_event(at, dx, gpui::ScrollPhase::Changed));
    }
    assert_eq!(space_switches(), before);
    visual.simulate_event(swipe_event(at, 0.0, lift));
    let ticks = space_switches() - before;
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(space_switches() - before, ticks);
    ticks
}

fn hold_mid_swipe_over_strip(browser: &Browser, cx: &mut TestAppContext) {
    let strip = browser.drawn(cx, "tab-strip");
    let at = strip.center();
    let window = browser.window.as_str().to_owned();
    let position = || {
        crate::sidebar::pager::with_pager(&window, |pager| {
            pager.position(crate::sidebar::motion_clock::now())
        })
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..40 {
        if position() > 0.3 {
            break;
        }
        visual.simulate_event(swipe_event(at, -30.0, gpui::ScrollPhase::Changed));
    }
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        crate::sidebar::pager::with_pager(&window, |pager| pager.tracking()),
        "the strip swipe is held mid-gesture"
    );
    let held = position();
    assert!(held > 0.2 && held < 0.8, "{held}");
}

fn strip_let_go(browser: &Browser, cx: &mut TestAppContext) {
    let window = browser.window.as_str().to_owned();
    assert!(
        !crate::sidebar::pager::with_pager(&window, |pager| pager.engaged()),
        "the strip lets go of a swipe whose lift went to another view"
    );
    browser.redraw(cx);
    assert!(crate::sidebar::pager::settling(&window));
    for _ in 0..60 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        cx.simulate_display_frame(browser.handle.into());
        cx.run_until_parked();
    }
    assert!(
        !crate::sidebar::pager::settling(&window),
        "the window keeps drawing until the strip's pager settles"
    );
    browser.settle_rows(cx);
    assert!(!crate::sidebar::pager::active(&window));
    let shown = profile_of(browser);
    let page = browser
        .state()
        .profile_order
        .iter()
        .position(|profile| *profile == shown)
        .expect("the shown profile") as f32;
    assert_eq!(
        crate::sidebar::pager::with_pager(&window, |pager| {
            pager.position(crate::sidebar::motion_clock::now())
        }),
        page,
        "the strip rests on the shown profile's page"
    );
}

#[gpui::test]
fn a_press_lets_go_of_a_top_strip_swipe_whose_lift_never_reached_the_strip(
    cx: &mut TestAppContext,
) {
    crate::sidebar::motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let s = two_profiles(cx);
    let (browser, idle) = (s.browser, s.home_idle);
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.redraw(cx);
    let home = browser.profile();
    hold_mid_swipe_over_strip(&browser, cx);
    let page = browser.drawn(cx, "page").center();
    browser.click_at(cx, page);
    strip_let_go(&browser, cx);
    assert_eq!(profile_of(&browser), home);
    let chip = browser.drawn(cx, super::support::tab_selector("strip-tab", &idle));
    browser.click_at(cx, chip.center());
    assert_eq!(browser.active(), idle, "the strip takes presses again");
}

#[gpui::test]
fn a_top_strip_swipe_lifted_over_the_page_ends_there(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let (browser, _) = top_strip_profiles(cx, 0);
    hold_mid_swipe_over_strip(&browser, cx);
    let page = browser.drawn(cx, "page").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(page, None, Modifiers::none());
    visual.simulate_event(swipe_event(page, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();
    browser.redraw(cx);
    strip_let_go(&browser, cx);
}

#[gpui::test]
fn a_swipe_over_the_tab_strip_switches_profile_like_the_old_strip(cx: &mut TestAppContext) {
    let (browser, home) = top_strip_profiles(cx, 0);
    assert_eq!(
        swipe_over_strip(&browser, cx, -40.0, gpui::ScrollPhase::Ended),
        1
    );
    assert_ne!(
        profile_of(&browser),
        home,
        "the old strip lays a ProfileSwipeArea over itself, so a swipe there pages profiles"
    );
}

#[gpui::test]
fn repeated_strip_swipes_page_from_the_profile_now_shown(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let (browser, home) = top_strip_profiles(cx, 0);
    browser.create_profile(cx, "Travel", None);
    let order = browser.state().profile_order.clone();
    assert_eq!(home, order[0]);
    let dx = f32::from(browser.drawn(cx, "tab-strip").size.width) / 6.0;
    for (delta, target) in [(-dx, 1), (-dx, 2), (dx, 1), (dx, 0)] {
        assert_eq!(
            swipe_over_strip(&browser, cx, delta, gpui::ScrollPhase::Ended),
            1
        );
        assert_eq!(profile_of(&browser), order[target]);
        browser.settle_rows(cx);
    }
}

#[gpui::test]
fn a_swipe_over_a_strip_that_can_still_scroll_scrolls_it_first(cx: &mut TestAppContext) {
    let (browser, home) = top_strip_profiles(cx, 30);
    assert_eq!(
        swipe_over_strip(&browser, cx, 40.0, gpui::ScrollPhase::Ended),
        0
    );
    assert_eq!(
        profile_of(&browser),
        home,
        "the old swipe yields while the content under it can scroll that way (NativeContentScrolls)"
    );
}

#[gpui::test]
fn a_showing_selected_row_pill_slides_with_its_page_mid_swipe(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    browser.switch_profile(cx, &home);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://long{i}.test/page")))
        .collect();
    browser.activate_tab(cx, &tabs[39]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let list = browser.drawn(cx, "sidebar-list");
    let mut visual = browser.visual(cx);
    for _ in 0..4 {
        visual.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(
        crate::sidebar::selected_pill::SETTLE_MS,
    ));
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(
        crate::sidebar::selected_pill::ENTER_MS,
    ));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "selected-row-pill").is_some(),
        "the pill shows before the swipe"
    );
    let row = |cx: &mut TestAppContext| browser.drawn(cx, row_selector(&tabs[0]));
    let pill = |cx: &mut TestAppContext| browser.drawn(cx, "selected-row-pill");
    let before = pill(cx).origin.x - row(cx).origin.x;
    hold_mid_swipe(&browser, cx);
    browser.redraw(cx);
    let built = crate::sidebar::tab_row::rows_built();
    crate::sidebar::motion_clock::advance(std::time::Duration::from_secs_f64(1.0 / 120.0));
    visual.simulate_event(swipe_event(
        list.center(),
        -20.0,
        gpui::ScrollPhase::Changed,
    ));
    visual.run_until_parked();
    assert_eq!(
        crate::sidebar::tab_row::rows_built(),
        built,
        "a stationary pill can slide with the cached page"
    );
    let slid = row(cx).origin.x - list.origin.x;
    assert!(slid.abs() > gpui::px(20.), "the page slid {slid:?}");
    let during = pill(cx).origin.x - row(cx).origin.x;
    assert!(
        (during - before).abs() <= gpui::px(1.),
        "the pill rides with its page: {before:?} from its row before, {during:?} mid-swipe"
    );
}

#[gpui::test]
fn a_showing_selected_row_pill_clips_to_the_sidebar_on_right_swipe(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("glassTintAmount", 0.5),
    );
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work: ProfileId = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.switch_profile(cx, &work);
    assert_ne!(browser.profile(), home);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://work{i}.test/page")))
        .collect();
    browser.activate_tab(cx, &tabs[39]);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let list = browser.drawn(cx, "sidebar-list");
    let mut visual = browser.visual(cx);
    for _ in 0..4 {
        visual.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(
        crate::sidebar::selected_pill::SETTLE_MS,
    ));
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(
        crate::sidebar::selected_pill::ENTER_MS,
    ));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "selected-row-pill").is_some());
    let sidebar = browser.drawn(cx, "sidebar-pages");
    let at = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..4 {
        visual.simulate_event(swipe_event(at, 25.0, gpui::ScrollPhase::Changed));
    }
    visual.run_until_parked();
    browser.redraw(cx);
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let expected_mask = sidebar.scale(scale);
        let max_right = f32::from(sidebar.right()) * scale + 1.0;
        let scene = window.rendered_scene();
        assert!(
            !scene.liquid_glass_regions.is_empty(),
            "expected at least one sidebar glass region mid-swipe"
        );
        for region in &scene.liquid_glass_regions {
            assert_ne!(
                region.id, 0,
                "sidebar glass region must carry a stable id: {region:?}"
            );
            assert_eq!(region.content_mask, expected_mask);
            let visible = region.visible_bounds();
            if !visible.is_empty() {
                assert!(
                    visible.right().0 <= max_right,
                    "glass region leaked past sidebar right edge {max_right}: {visible:?}"
                );
            }
        }
    });
}

fn space_switches() -> usize {
    crate::primitives::haptics::space_switch_ticks()
}

fn swipe_sidebar(browser: &Browser, cx: &mut TestAppContext, lift: gpui::ScrollPhase) {
    let at = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..12 {
        visual.simulate_event(swipe_event(at, -40.0, gpui::ScrollPhase::Changed));
    }
    visual.simulate_event(swipe_event(at, 0.0, lift));
    visual.run_until_parked();
    browser.redraw(cx);
    browser.settle_rows(cx);
}

#[gpui::test]
fn a_sidebar_swipe_releases_the_pager_within_fifteen_display_frames(cx: &mut TestAppContext) {
    use crate::sidebar::{motion_clock, pager};
    use std::time::Duration;

    motion_clock::step_by_hand();
    let _clock = SteppedClock;
    let browser = two_profiles(cx).browser;
    let home = profile_of(&browser);
    let sidebar = browser.drawn(cx, "sidebar");
    let at = sidebar.center();
    let step = -f32::from(sidebar.size.width) / 8.0;
    let tick = Duration::from_secs_f64(1.0 / 60.0);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    let started = std::time::Instant::now();
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    for _ in 0..10 {
        visual.simulate_event(swipe_event(at, step, gpui::ScrollPhase::Changed));
    }
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();
    browser.redraw(cx);
    assert_ne!(profile_of(&browser), home);
    let id = browser.window.as_str();
    assert!(pager::settling(id));
    let mut frames = 0;
    while pager::settling(id) && frames < 60 {
        motion_clock::advance(tick);
        cx.executor().advance_clock(tick);
        cx.simulate_display_frame(browser.handle.into());
        cx.run_until_parked();
        frames += 1;
    }
    if std::env::var_os("ARDIA_MOTION_DUMP").is_some() {
        eprintln!(
            "swipe frames={frames} elapsed_us={}",
            started.elapsed().as_micros()
        );
    }
    assert!(frames <= 15, "swipe took {frames} frames to settle");
    assert!(!pager::active(id));
}

#[gpui::test]
fn a_completed_space_switch_ticks_the_trackpad_exactly_once(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    let browser = s.browser;
    let home = browser.profile();
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|profile| **profile != home)
        .cloned()
        .expect("the work profile");
    let before = space_switches();
    browser.switch_profile(cx, &work);
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert_eq!(profile_of(&browser), work);
    assert_eq!(space_switches() - before, 1, "one switch, one tick");
    browser.switch_profile(cx, &work);
    browser.redraw(cx);
    browser.redraw(cx);
    assert_eq!(
        space_switches() - before,
        1,
        "switching to the Space already shown is no transition"
    );
    browser.click(cx, super::support::dot_selector(&home));
    browser.redraw(cx);
    assert_eq!(profile_of(&browser), home);
    assert_eq!(space_switches() - before, 2, "a Space dot click ticks once");
}

#[gpui::test]
fn a_swipe_that_lands_on_the_next_space_ticks_once_on_lift(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    let browser = s.browser;
    let home = browser.profile();
    let before = space_switches();
    swipe_sidebar(&browser, cx, gpui::ScrollPhase::Ended);
    assert_ne!(profile_of(&browser), home);
    assert_eq!(
        space_switches() - before,
        1,
        "crossing the halfway point and landing is a single tick, not one per detent"
    );
}

#[gpui::test]
fn a_cancelled_swipe_never_ticks(cx: &mut TestAppContext) {
    let s = two_profiles(cx);
    let browser = s.browser;
    let home = browser.profile();
    let before = space_switches();
    swipe_sidebar(&browser, cx, gpui::ScrollPhase::Cancelled);
    assert_eq!(profile_of(&browser), home);
    assert_eq!(
        space_switches() - before,
        0,
        "a swipe that springs back to its Space is no transition"
    );
}

#[gpui::test]
fn a_cancelled_top_strip_swipe_never_ticks(cx: &mut TestAppContext) {
    let (browser, home) = top_strip_profiles(cx, 0);
    assert_eq!(
        swipe_over_strip(&browser, cx, -40.0, gpui::ScrollPhase::Cancelled),
        0
    );
    assert_eq!(profile_of(&browser), home);
}

#[gpui::test]
fn a_top_strip_swipe_past_the_first_profile_never_ticks(cx: &mut TestAppContext) {
    let (browser, home) = top_strip_profiles(cx, 0);
    assert_eq!(
        swipe_over_strip(&browser, cx, 40.0, gpui::ScrollPhase::Ended),
        0
    );
    assert_eq!(profile_of(&browser), home);
}

#[gpui::test]
fn the_space_shortcut_ticks_once_per_switch(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let s = two_profiles(cx);
    let browser = s.browser;
    let order = browser.state().profile_order.clone();
    let before = space_switches();
    browser.keys(cx, "ctrl-2");
    browser.redraw(cx);
    assert_eq!(profile_of(&browser), order[1]);
    assert_eq!(space_switches() - before, 1);
    browser.keys(cx, "ctrl-2");
    browser.redraw(cx);
    assert_eq!(
        space_switches() - before,
        1,
        "the shown Space's own shortcut is a no-op"
    );
    browser.keys(cx, "ctrl-1");
    browser.redraw(cx);
    assert_eq!(profile_of(&browser), order[0]);
    assert_eq!(space_switches() - before, 2);
}
