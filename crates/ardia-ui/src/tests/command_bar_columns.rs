use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, FRAME};
use crate::UiHost as _;

const SAME_COLUMN: f32 = 0.5;

fn open_results(
    cx: &mut TestAppContext,
    placement: &str,
    style: &str,
    address: &str,
    query: &str,
    scale: f64,
) -> Browser {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("addressBar", address)
                .set("interfaceScale", serde_json::json!(scale))
                .set("interfaceStyle", style)
                .set("commandBarPlacement", placement),
            from_sync: false,
        });
    });
    browser.redraw(cx);
    browser.keys(
        cx,
        if placement == "centred" {
            "cmd-t"
        } else {
            "cmd-l"
        },
    );
    browser.typed(cx, query);
    for _ in 0..20 {
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        browser.redraw(cx);
    }
    browser
}

fn center_x(bounds: Bounds<Pixels>) -> f32 {
    f32::from(bounds.center().x)
}

#[gpui::test]
fn the_command_bar_query_heads_the_icon_and_text_columns_of_its_results(cx: &mut TestAppContext) {
    for placement in ["field", "centred"] {
        for style in ["glass", "classic"] {
            let browser = open_results(cx, placement, style, "toolbar", "zzzz-no-such-qqqxv", 1.0);
            let case = format!("{placement}/{style}");
            let result = browser.drawn(cx, "suggestion-0");
            assert_eq!(
                f32::from(result.size.height),
                crate::little_search::ROW_HEIGHT,
                "{case}"
            );
            assert_eq!(
                f32::from(result.size.height),
                crate::content::split_empty::SPLIT_ROW_HEIGHT,
                "{case}"
            );
            let field_icon = browser.drawn(cx, "command-leading-icon");
            let row_icon = browser.drawn(cx, "suggestion-icon-0");
            let field_text = browser.drawn(cx, "command-field");
            let row_text = browser.drawn(cx, "suggestion-title-0");
            assert_eq!(
                f32::from(row_text.size.height),
                crate::primitives::tokens::line_height::title()
            );
            let icon_step = center_x(field_icon) - center_x(row_icon);
            assert!(
                icon_step.abs() <= SAME_COLUMN,
                "{case}: the query's icon sits {icon_step:+.1} pt off the result icons' center"
            );
            let text_step = f32::from(field_text.left() - row_text.left());
            assert!(
                text_step.abs() <= SAME_COLUMN,
                "{case}: the query starts {text_step:+.1} pt off the result titles"
            );
            browser.update(cx, |_, window, _| window.remove_window());
            cx.run_until_parked();
        }
    }
}

#[gpui::test]
fn fractional_scale_keeps_page_action_and_calculator_rows_in_the_query_columns(
    cx: &mut TestAppContext,
) {
    use ardia_state::omnibox::suggest::Suggestion;
    for (address, query, scale) in [
        ("sidebar", "2+2", 1.25),
        ("toolbar", "reload", 1.1),
        ("toolbar", "google.com", 0.9),
    ] {
        let browser = open_results(cx, "field", "classic", address, query, scale);
        let index = browser
            .view(cx, |view| {
                view.panel().result.items.iter().position(|item| {
                    matches!(
                        (query, item),
                        ("2+2", Suggestion::Calc { .. })
                            | ("reload", Suggestion::Action { .. })
                            | ("google.com", Suggestion::Page { .. })
                    )
                })
            })
            .unwrap_or_else(|| panic!("missing result for {query}"));
        let icon = browser.drawn(cx, "command-leading-icon");
        let field = browser.drawn(cx, "command-field");
        browser.update(cx, |_, window, _| {
            let mark = window
                .debug_bounds(&format!("suggestion-icon-{index}"))
                .unwrap();
            let title = window
                .debug_bounds(&format!("suggestion-title-{index}"))
                .unwrap();
            assert_eq!(icon.center().x, mark.center().x, "{query}");
            assert_eq!(field.left(), title.left(), "{query}");
        });
        browser.remove_window(cx);
    }
}

#[test]
fn suggestion_margins_fit_the_search_window_and_split_rows_fit_without_margins() {
    use crate::content::split_empty::{
        LIST_GAP, PANE_PADDING, PANEL_PADDING_Y, header_height, rows_that_fit,
    };
    use crate::little_search::{FIELD_HEIGHT, LIST_PADDING, SHADOW_ROOM, window_size};
    use crate::omnibox::{
        SUGGESTION_LIMIT,
        view::{ROW_GAP_Y, ROW_HEIGHT},
    };

    let pitch = ROW_HEIGHT + 2.0 * ROW_GAP_Y;
    crate::scale::for_each_test_scale(|scale| {
        for backing in [1., 2., 3.] {
            let snap = |points: f32| crate::scale::snap_to_device(points * scale, backing);
            let content = snap(FIELD_HEIGHT)
                + 2. * snap(LIST_PADDING)
                + 1.0
                + snap(pitch) * SUGGESTION_LIMIT as f32;
            let spare = window_size(scale)[1] - content - 2. * snap(SHADOW_ROOM);
            assert!((-0.01..=6.).contains(&spare), "{scale} {backing} {spare}");
        }
    });
    let header = 2.0 * (PANE_PADDING + PANEL_PADDING_Y) + header_height() + LIST_GAP;
    for rows in 1..=SUGGESTION_LIMIT {
        let boundary = header + rows as f32 * ROW_HEIGHT;
        assert_eq!(rows_that_fit(boundary.next_down()), rows - 1);
        assert_eq!(rows_that_fit(boundary), rows);
        assert_eq!(rows_that_fit(boundary.next_up()), rows);
    }
}

#[gpui::test]
fn little_search_draws_the_same_result_height_as_the_command_bar(cx: &mut TestAppContext) {
    let browser = open_results(
        cx,
        "centred",
        "glass",
        "toolbar",
        "zzzz-no-such-qqqxv",
        1.25,
    );
    let main = browser.drawn(cx, "suggestion-0");
    let handle = cx
        .update(|cx| crate::little_search::open(browser.host.clone(), true, cx))
        .expect("Little Ardia search opens");
    cx.run_until_parked();
    let mut search = gpui::VisualTestContext::from_window(handle, cx);
    search.simulate_input("zzzz-no-such-qqqxv");
    search.run_until_parked();
    let row = search
        .debug_bounds("little-search-row-0")
        .expect("Little Ardia renders a suggestion");
    assert_eq!(row.size.height, main.size.height);
    let query = search.debug_bounds("little-search-input").unwrap();
    let title = search.debug_bounds("little-search-title-0").unwrap();
    assert_eq!(query.left(), title.left());
}

#[gpui::test]
fn little_search_keeps_shadow_room_under_eight_rows(cx: &mut TestAppContext) {
    use crate::little_search::{LIST_PADDING, SHADOW_ROOM};
    use crate::primitives::suggestion::ROW_GAP_Y;
    for scale in [0.8, 1.0, 1.25] {
        let browser = open_results(cx, "centred", "glass", "toolbar", "sample", scale);
        for index in 0..10 {
            browser.new_tab(cx, &format!("https://sample-{index}.example/"));
        }
        let handle = cx
            .update(|cx| crate::little_search::open(browser.host.clone(), true, cx))
            .unwrap();
        cx.run_until_parked();
        let mut search = gpui::VisualTestContext::from_window(handle, cx);
        search.simulate_input("sample");
        search.run_until_parked();
        for backing in [1., 2., 3.] {
            search.simulate_scale_factor_change(backing);
            search.run_until_parked();
            let last = search
                .debug_bounds("little-search-row-7")
                .expect("eight visible suggestions");
            let height = search.update(|window, _| window.viewport_size().height);
            let gap = f32::from(height - last.bottom());
            let expected: f32 = [SHADOW_ROOM, LIST_PADDING, ROW_GAP_Y]
                .iter()
                .map(|size| crate::scale::snap_to_device(size * scale as f32, backing))
                .sum();
            assert!(
                gap >= expected - 0.01,
                "scale {scale}, backing {backing}, actual {gap}, expected {expected}"
            );
        }
    }
}

#[gpui::test]
fn split_query_and_prompt_align_with_suggestion_titles(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let candidate = browser.new_tab(cx, "https://match.example/");
    browser.new_tab(cx, "https://active.example/");
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: ardia_state::splits::SplitSide::Right,
            url: None,
        },
    );
    browser.settle_split_motion(cx);
    let prompt = browser.drawn(cx, "split-empty-input");
    let empty_title = browser.update(cx, |_, window, _| {
        window
            .debug_bounds(&format!("split-empty-tab-{candidate}-title"))
            .unwrap()
    });
    assert_eq!(prompt.left(), empty_title.left());
    let state = browser.state();
    let pane = browser.active();
    let tabs = crate::content::split_empty::split_suggestions(&state, &pane);
    assert!(tabs.contains(&candidate));
    for fits in 0..=crate::content::split_empty::SUGGESTED_TABS {
        assert_eq!(
            crate::content::split_empty::visible_tabs(&state, &pane, fits),
            tabs[..fits.min(tabs.len())]
        );
    }
    browser.typed(cx, "match");
    browser.redraw(cx);
    let query = browser.drawn(cx, "split-empty-input");
    let title = browser.drawn(cx, "split-empty-item-0-title");
    assert_eq!(prompt.left(), query.left());
    assert_eq!(query.left(), title.left());
}
