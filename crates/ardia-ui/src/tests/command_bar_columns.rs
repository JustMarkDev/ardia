use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, FRAME};
use crate::UiHost as _;

const SAME_COLUMN: f32 = 0.5;

fn open_results(cx: &mut TestAppContext, placement: &str, style: &str) -> Browser {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("interfaceStyle", style)
                .set("commandBarPlacement", placement),
            from_sync: false,
        });
    });
    browser.redraw(cx);
    browser.keys(cx, "cmd-t");
    browser.typed(cx, "zzzz-no-such-qqqxv");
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
            let browser = open_results(cx, placement, style);
            let case = format!("{placement}/{style}");
            let field_icon = browser.drawn(cx, "command-leading-icon");
            let row_icon = browser.drawn(cx, "suggestion-icon-0");
            let field_text = browser.drawn(cx, "command-field");
            let row_text = browser.drawn(cx, "suggestion-title-0");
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
