use ardia_state::model::{Orientation, TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::{Browser, InWindow};
use crate::primitives::fade_label::take_painted_labels;
use crate::sidebar::row_look::{SLEEPING_TITLE_OPACITY, row_marks};

fn key(prefix: &str, id: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", id.as_str()).into_boxed_str())
}

struct RegionPaint {
    bars: Vec<[f32; 4]>,
    title_alphas: Vec<f32>,
}

fn inspect_region(
    browser: &Browser,
    cx: &mut TestAppContext,
    region: gpui::Bounds<gpui::Pixels>,
) -> RegionPaint {
    let _ = take_painted_labels();
    let bars = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let left = f32::from(region.origin.x);
        let right = left + f32::from(region.size.width);
        let top = f32::from(region.origin.y) + 2.0;
        let bottom = f32::from(region.origin.y) + f32::from(region.size.height) - 2.0;
        scene
            .quads
            .iter()
            .filter(|quad| {
                quad.background
                    .as_solid()
                    .is_some_and(|color| color.a > 0.0)
            })
            .map(|quad| {
                let b = quad.bounds;
                [
                    b.origin.x.0 / scale,
                    b.origin.y.0 / scale,
                    b.size.width.0 / scale,
                    b.size.height.0 / scale,
                ]
            })
            .filter(|&[x, y, w, h]| {
                h <= 1.5
                    && w >= 12.0
                    && x >= left
                    && x + w <= right + 1.0
                    && y >= top
                    && y + h <= bottom
            })
            .collect::<Vec<_>>()
    });
    let labels = take_painted_labels();
    let left = f32::from(region.origin.x);
    let right = left + f32::from(region.size.width);
    let top = f32::from(region.origin.y);
    let bottom = top + f32::from(region.size.height);
    let title_alphas = labels
        .into_iter()
        .filter(|(bounds, _)| {
            let center = bounds.center();
            let x = f32::from(center.x);
            let y = f32::from(center.y);
            x >= left && x <= right && y >= top && y <= bottom
        })
        .map(|(_, color)| color.a)
        .collect();
    RegionPaint { bars, title_alphas }
}

fn setup_browser(cx: &mut TestAppContext, layout: TabLayout, appearance: &str) -> Browser {
    setup_look(cx, layout, appearance, true, true)
}

fn setup_look(
    cx: &mut TestAppContext,
    layout: TabLayout,
    appearance: &str,
    fade: bool,
    strike: bool,
) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout,
        },
    );
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("strikeSleepingTabs", strike)
            .set("fadeUnloadedTabs", fade)
            .set("appearance", appearance),
    );
    browser
}

fn assert_dimmed_relative(label: &str, asleep_alphas: &[f32], awake_alpha: f32) {
    let expected = awake_alpha * SLEEPING_TITLE_OPACITY;
    assert!(
        !asleep_alphas.is_empty() && asleep_alphas.iter().all(|&a| (a - expected).abs() < 1e-3),
        "{label}: expected painted title alpha {expected} (awake {awake_alpha} * {SLEEPING_TITLE_OPACITY}), got {asleep_alphas:?}"
    );
}

#[gpui::test]
fn a_sleeping_tabs_title_is_dimmed_without_a_line_through_it(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Sidebar, appearance);
        let asleep = browser.new_tab(cx, "https://clamav.example/");
        let awake_inactive = browser.new_tab(cx, "https://awake-bg.example/");
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.sleep_tabs(cx, vec![asleep.clone()]);
        browser.settle_rows(cx);
        browser.redraw(cx);
        let state = browser.state();
        let sleeping_marks = row_marks(&state, state.tab(asleep.as_str()).expect("sleeping tab"));
        let awake_marks = row_marks(
            &state,
            state.tab(awake_inactive.as_str()).expect("awake tab"),
        );
        assert!(sleeping_marks.dim_title && sleeping_marks.faded);
        assert!(!awake_marks.dim_title && !awake_marks.faded);

        let awake_row = browser
            .bounds(cx, key("tab-row", &awake_inactive))
            .unwrap_or_else(|| panic!("{appearance}: the awake tab's row is drawn"));
        let awake_paint = inspect_region(&browser, cx, awake_row);
        let awake_alpha = *awake_paint
            .title_alphas
            .first()
            .unwrap_or_else(|| panic!("{appearance}: awake tab painted its title"));

        let asleep_row = browser
            .bounds(cx, key("tab-row", &asleep))
            .unwrap_or_else(|| panic!("{appearance}: the sleeping tab's row is drawn"));
        let asleep_paint = inspect_region(&browser, cx, asleep_row);
        assert!(
            asleep_paint.bars.is_empty(),
            "{appearance}: a thin bar runs through the sleeping tab's title: {:?}",
            asleep_paint.bars
        );
        assert_dimmed_relative(
            &format!("{appearance} regular row"),
            &asleep_paint.title_alphas,
            awake_alpha,
        );
    }
}

#[gpui::test]
fn a_sleeping_pinned_away_row_and_split_pane_have_no_strike_bar(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Sidebar, appearance);
        let pinned = browser.new_tab(cx, "https://docs.example/home");
        browser.pin_tabs(cx, vec![pinned.clone()], Some(TabPin::Row));
        browser.act(
            cx,
            Action::Navigate {
                tab: pinned.clone(),
                input: "https://docs.example/other".into(),
            },
        );
        let awake_bg = browser.new_tab(cx, "https://awake-ref.example/");
        let split_left = browser.new_tab(cx, "https://left.example/");
        let split_right = browser.new_tab(cx, "https://right.example/");
        browser.split_tabs(
            cx,
            vec![split_left.clone(), split_right.clone()],
            Orientation::Horizontal,
        );
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.sleep_tabs(
            cx,
            vec![pinned.clone(), split_left.clone(), split_right.clone()],
        );
        browser.settle_rows(cx);
        browser.redraw(cx);

        let state = browser.state();
        assert!(row_marks(&state, state.tab(pinned.as_str()).expect("pinned")).dim_title);
        assert!(row_marks(&state, state.tab(split_left.as_str()).expect("split left")).dim_title);
        assert!(
            row_marks(
                &state,
                state.tab(split_right.as_str()).expect("split right")
            )
            .dim_title
        );

        let awake_row = browser
            .bounds(cx, key("tab-row", &awake_bg))
            .unwrap_or_else(|| panic!("{appearance}: awake reference row is drawn"));
        let awake_paint = inspect_region(&browser, cx, awake_row);
        let awake_alpha = *awake_paint
            .title_alphas
            .first()
            .unwrap_or_else(|| panic!("{appearance}: awake reference painted its title"));

        let pinned_row = browser
            .bounds(cx, key("tab-row", &pinned))
            .unwrap_or_else(|| panic!("{appearance}: pinned away row is drawn"));
        let pinned_paint = inspect_region(&browser, cx, pinned_row);
        assert!(
            pinned_paint.bars.is_empty(),
            "{appearance}: a thin bar runs through the pinned away row: {:?}",
            pinned_paint.bars
        );
        assert_dimmed_relative(
            &format!("{appearance} pinned away row"),
            &pinned_paint.title_alphas,
            awake_alpha,
        );

        for pane in [&split_left, &split_right] {
            let pane_bounds = browser
                .bounds(cx, key("split-pane", pane))
                .unwrap_or_else(|| panic!("{appearance}: split pane {pane} is drawn"));
            let pane_paint = inspect_region(&browser, cx, pane_bounds);
            assert!(
                pane_paint.bars.is_empty(),
                "{appearance}: a thin bar runs through split pane {pane}: {:?}",
                pane_paint.bars
            );
            assert_dimmed_relative(
                &format!("{appearance} split pane {pane}"),
                &pane_paint.title_alphas,
                awake_alpha,
            );
        }
    }
}

#[gpui::test]
fn a_sleeping_tab_on_the_top_strip_has_no_line_through_its_title(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Top, appearance);
        let asleep = browser.new_tab(cx, "https://clamav.example/");
        let _active = browser.new_tab(cx, "https://awake.example/");
        browser.sleep_tabs(cx, vec![asleep.clone()]);
        browser.settle_rows(cx);
        browser.redraw(cx);
        let chip = browser
            .bounds(cx, key("strip-tab", &asleep))
            .unwrap_or_else(|| panic!("{appearance}: the sleeping tab's chip is drawn"));
        let paint = inspect_region(&browser, cx, chip);
        assert!(
            paint.bars.is_empty(),
            "{appearance}: a thin bar runs through the sleeping tab's chip: {:?}",
            paint.bars
        );
    }
}

fn title_alpha(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> Vec<f32> {
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    inspect_region(browser, cx, bounds).title_alphas
}

fn first_alpha(label: &str, alphas: &[f32]) -> f32 {
    *alphas
        .first()
        .unwrap_or_else(|| panic!("{label}: a title is painted"))
}

fn assert_full_ink(label: &str, alphas: &[f32], awake_alpha: f32) {
    assert!(
        !alphas.is_empty() && alphas.iter().all(|&a| (a - awake_alpha).abs() < 1e-3),
        "{label}: expected full title alpha {awake_alpha}, got {alphas:?}"
    );
}

fn hover(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    visual.run_until_parked();
}

fn unhover(browser: &Browser, cx: &mut TestAppContext) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(point(px(900.), px(600.)), None, Modifiers::none());
    visual.run_until_parked();
}

fn wake(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    let url = browser
        .state()
        .tab(tab.as_str())
        .expect("the tab")
        .url
        .clone();
    browser.update_page(
        cx,
        tab,
        ardia_state::PageUpdate {
            url: Some(url),
            loading: Some(true),
            ..Default::default()
        },
    );
    browser.settle_rows(cx);
    browser.redraw(cx);
}

fn close(browser: Browser, cx: &mut TestAppContext) {
    browser.update(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
}

#[gpui::test]
fn the_faded_look_dims_a_sleeping_rows_title_until_it_is_hovered_or_loads(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_look(cx, TabLayout::Sidebar, appearance, true, false);
        let asleep = browser.new_tab(cx, "https://asleep.example/");
        let awake = browser.new_tab(cx, "https://awake-bg.example/");
        let split_left = browser.new_tab(cx, "https://left.example/");
        let split_right = browser.new_tab(cx, "https://right.example/");
        browser.split_tabs(
            cx,
            vec![split_left.clone(), split_right.clone()],
            Orientation::Horizontal,
        );
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.sleep_tabs(cx, vec![asleep.clone(), split_left.clone()]);
        browser.settle_rows(cx);
        unhover(&browser, cx);
        browser.redraw(cx);

        let state = browser.state();
        let marks = row_marks(&state, state.tab(asleep.as_str()).expect("asleep"));
        assert!(marks.faded && marks.dim_title, "{appearance}: {marks:?}");

        let awake_alpha = first_alpha(
            appearance,
            &title_alpha(&browser, cx, key("tab-row", &awake)),
        );
        assert_dimmed_relative(
            &format!("{appearance} faded row"),
            &title_alpha(&browser, cx, key("tab-row", &asleep)),
            awake_alpha,
        );
        assert_dimmed_relative(
            &format!("{appearance} faded split pane"),
            &title_alpha(&browser, cx, key("split-pane", &split_left)),
            awake_alpha,
        );
        assert_full_ink(
            &format!("{appearance} awake split pane"),
            &title_alpha(&browser, cx, key("split-pane", &split_right)),
            awake_alpha,
        );

        hover(&browser, cx, key("tab-row", &asleep));
        browser.redraw(cx);
        assert_full_ink(
            &format!("{appearance} hovered faded row"),
            &title_alpha(&browser, cx, key("tab-row", &asleep)),
            awake_alpha,
        );
        unhover(&browser, cx);
        browser.redraw(cx);
        assert_dimmed_relative(
            &format!("{appearance} faded row after hover"),
            &title_alpha(&browser, cx, key("tab-row", &asleep)),
            awake_alpha,
        );

        wake(&browser, cx, &asleep);
        assert_full_ink(
            &format!("{appearance} loading row"),
            &title_alpha(&browser, cx, key("tab-row", &asleep)),
            awake_alpha,
        );
        close(browser, cx);
    }
}

#[gpui::test]
fn a_sleeping_top_strip_chip_dims_its_title_until_it_is_hovered_or_loads(cx: &mut TestAppContext) {
    for (fade, strike) in [(true, false), (false, true)] {
        for appearance in ["light", "dark"] {
            let label = format!("{appearance} fade={fade} strike={strike}");
            let browser = setup_look(cx, TabLayout::Top, appearance, fade, strike);
            let asleep = browser.new_tab(cx, "https://asleep.example/");
            let awake = browser.new_tab(cx, "https://awake-bg.example/");
            let _active = browser.new_tab(cx, "https://active.example/");
            browser.sleep_tabs(cx, vec![asleep.clone()]);
            browser.settle_rows(cx);
            unhover(&browser, cx);
            browser.redraw(cx);

            let awake_alpha = first_alpha(
                &label,
                &title_alpha(&browser, cx, key("strip-title", &awake)),
            );
            assert_dimmed_relative(
                &format!("{label} strip chip"),
                &title_alpha(&browser, cx, key("strip-title", &asleep)),
                awake_alpha,
            );

            hover(&browser, cx, key("strip-tab", &asleep));
            browser.redraw(cx);
            assert_full_ink(
                &format!("{label} hovered strip chip"),
                &title_alpha(&browser, cx, key("strip-title", &asleep)),
                awake_alpha,
            );
            unhover(&browser, cx);
            browser.redraw(cx);

            wake(&browser, cx, &asleep);
            assert_full_ink(
                &format!("{label} loading strip chip"),
                &title_alpha(&browser, cx, key("strip-title", &asleep)),
                awake_alpha,
            );
            close(browser, cx);
        }
    }
}

#[gpui::test]
fn a_sleeping_half_of_a_top_strip_split_chip_dims_its_title(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_look(cx, TabLayout::Top, appearance, true, false);
        let awake = browser.new_tab(cx, "https://awake-bg.example/");
        let left = browser.new_tab(cx, "https://left.example/");
        let right = browser.new_tab(cx, "https://right.example/");
        browser.split_tabs(
            cx,
            vec![left.clone(), right.clone()],
            Orientation::Horizontal,
        );
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.sleep_tabs(cx, vec![left.clone()]);
        browser.settle_rows(cx);
        unhover(&browser, cx);
        browser.redraw(cx);

        let awake_alpha = first_alpha(
            appearance,
            &title_alpha(&browser, cx, key("strip-title", &awake)),
        );
        assert_dimmed_relative(
            &format!("{appearance} sleeping split half"),
            &title_alpha(&browser, cx, key("strip-split-title", &left)),
            awake_alpha,
        );
        assert_full_ink(
            &format!("{appearance} awake split half"),
            &title_alpha(&browser, cx, key("strip-split-title", &right)),
            awake_alpha,
        );
    }
}

#[test]
fn sleeping_look_picker_labels_dim_title() {
    assert!(
        crate::settings::rows::SLEEPING_LOOKS
            .iter()
            .any(|&(value, label)| value == "strike" && label == "Dim title")
    );
}
