use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::shortcuts::Platform;
use gpui::TestAppContext;

use super::corner_plate_overlays::{Drawn, desktops};
use super::support::{Browser, SteppedClock};

const STEP: Duration = Duration::from_millis(8);

fn step(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::advance(STEP);
    cx.executor().advance_clock(STEP);
}

fn through_a_dock_slide<T>(
    browser: &Browser,
    cx: &mut TestAppContext,
    probe: impl Fn(&Browser, &mut TestAppContext) -> T,
) -> Vec<T> {
    browser.keys(cx, "cmd-s");
    browser.redraw(cx);
    let mut frames = vec![probe(browser, cx)];
    for _ in 0..90 {
        step(cx);
        browser.redraw(cx);
        frames.push(probe(browser, cx));
    }
    frames
}

fn glides(name: &str, values: &[f32]) {
    let travel = (values[values.len() - 1] - values[0]).abs();
    assert!(travel > 4.0, "{name}: the edge moves, {values:?}");
    let moving = values
        .windows(2)
        .filter(|pair| (pair[1] - pair[0]).abs() > 0.01)
        .count();
    assert!(
        moving >= 4 && largest_step(values) < travel * 0.4,
        "{name}: the edge glides instead of jumping, {values:?}"
    );
    let toward = (values[values.len() - 1] - values[0]).signum();
    assert!(
        values
            .windows(2)
            .all(|pair| (pair[1] - pair[0]) * toward >= -0.01),
        "{name}: the edge never turns back, {values:?}"
    );
}

fn largest_step(values: &[f32]) -> f32 {
    values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

#[gpui::test]
fn the_url_field_glides_as_caption_buttons_move_to_the_corner(cx: &mut TestAppContext) {
    for (desktop, platform, buttons) in
        desktops()
            .into_iter()
            .chain([("macOS", Platform::Mac, None)])
    {
        let left = buttons.is_some_and(|layout| layout.left.iter().any(Option::is_some));
        let _drawn = Drawn::on(platform, buttons);
        let _clock = SteppedClock::start();
        for layout in [TabLayout::Sidebar, TabLayout::Top] {
            let browser = Browser::open(cx);
            browser.patch(cx, SettingsPatch::new().set("addressBar", "toolbar"));
            browser.set_tab_layout(cx, layout);
            browser.redraw(cx);
            for hiding in [true, false] {
                let frames = through_a_dock_slide(&browser, cx, |browser, cx| {
                    f32::from(browser.drawn(cx, "url-field").right())
                });
                let case = format!("{desktop}, {layout:?}, hiding={hiding}");
                let moves = match platform {
                    Platform::Windows => true,
                    Platform::Linux => left || layout == TabLayout::Top,
                    Platform::Mac => false,
                };
                if moves {
                    glides(&case, &frames);
                } else {
                    assert_eq!(largest_step(&frames), 0.0, "{case}: {frames:?}");
                }
            }
            browser.remove_window(cx);
        }
    }
}

#[gpui::test]
fn the_url_field_makes_room_for_the_update_button_on_the_value_that_fades_it_in(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.set_pending_update(Some(crate::host::PendingUpdate::ready("9.9.9")));
    });
    browser.patch(cx, SettingsPatch::new().set("addressBar", "toolbar"));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "toolbar-update").is_none(),
        "no update button beside the field while the tabs show"
    );
    let probe = |browser: &Browser, cx: &mut TestAppContext| {
        let field = browser.drawn(cx, "url-field");
        let update = browser.bounds(cx, "toolbar-update");
        (
            f32::from(field.right()),
            update.map(|b| f32::from(b.left())),
        )
    };
    for (name, appears) in [("hiding the tabs", true), ("showing the tabs", false)] {
        let frames = through_a_dock_slide(&browser, cx, probe);
        let edges: Vec<f32> = frames.iter().map(|f| f.0).collect();
        glides(name, &edges);
        let with_button = frames.iter().filter(|f| f.1.is_some()).count();
        assert!(
            with_button > 0 && with_button < frames.len(),
            "{name}: the button is drawn only while it fades, {frames:?}"
        );
        assert_eq!(
            frames.last().expect("frames").1.is_some(),
            appears,
            "{name}"
        );
        assert_eq!(
            frames.first().expect("frames").1.is_some(),
            !appears,
            "{name}: the button starts to move with the slide's first frame"
        );
        for (edge, button) in frames.iter().filter_map(|f| f.1.map(|b| (f.0, b))) {
            assert!(
                (button - edge - crate::sidebar::update_button::GAP).abs() < 0.5,
                "{name}: the button rides the field edge, {frames:?}"
            );
        }
    }
}

#[gpui::test]
fn the_incognito_badge_folds_into_the_url_field_with_the_dock_slide(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("showFullUrl", true),
    );
    browser.redraw(cx);
    let probe = |browser: &Browser, cx: &mut TestAppContext| {
        let field = browser.drawn(cx, "url-field");
        let trail = browser.drawn(cx, "url-trail-shown");
        f32::from(trail.left() - field.left())
    };
    for name in ["hiding the tabs", "showing the tabs"] {
        let frames = through_a_dock_slide(&browser, cx, probe);
        glides(name, &frames);
    }
}

fn pinned_extension(pinned: bool) -> crate::host_data::ExtensionItem {
    crate::host_data::ExtensionItem {
        id: "a".into(),
        name: "Alpha".into(),
        enabled: true,
        pinned,
        pinned_index: pinned.then_some(0),
        has_action: true,
        ..crate::host_data::ExtensionItem::default()
    }
}

#[gpui::test]
fn the_url_field_edge_glides_when_an_extension_is_pinned_or_unpinned(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![pinned_extension(false)]);
    });
    browser.patch(cx, SettingsPatch::new().set("addressBar", "toolbar"));
    browser.redraw(cx);
    for (name, pinned) in [("pinning", true), ("unpinning", false)] {
        browser.host.set_extensions(vec![pinned_extension(pinned)]);
        browser.update(cx, |_, window, _| window.refresh());
        browser.redraw(cx);
        let mut edges = vec![f32::from(browser.drawn(cx, "url-field").right())];
        for _ in 0..40 {
            step(cx);
            browser.redraw(cx);
            edges.push(f32::from(browser.drawn(cx, "url-field").right()));
        }
        assert_eq!(
            browser.bounds(cx, "toolbar-action:a").is_some(),
            pinned,
            "{name}"
        );
        glides(name, &edges);
    }
}
