use ardia_state::TabId;
use ardia_theme::RgbaColor;
use gpui::{AppContext as _, TestAppContext, VisualTestContext};

use super::support::{Browser, tab_row_selector};
use crate::primitives::theme_bridge::hsla;

const ALONE: &str = "ARDIA_UI_HOT_RELOAD_ALONE";
const ROW_HEIGHT: f32 = 44.0;

#[test]
fn a_dev_token_edit_redraws_the_open_window_in_place() {
    let module = module_path!().split_once("::").map_or("", |(_, rest)| rest);
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            &format!("{module}::a_dev_token_edit_lands_on_the_next_frame"),
            "--exact",
            "--test-threads=1",
        ])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let report =
        String::from_utf8_lossy(&ran.stdout).into_owned() + &String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{report}");
    assert!(report.contains("1 passed"), "{report}");
}

fn tab_ids(b: &Browser) -> Vec<TabId> {
    let state = b.state();
    let tabs = state.view_tabs(b.window.as_str(), None);
    tabs.iter().map(|tab| tab.id.clone()).collect()
}

fn frame(b: &Browser, cx: &mut TestAppContext) -> [(u64, u64); 3] {
    let root = b.handle.entity(cx).unwrap();
    cx.update_window(b.handle.into(), |_, window, cx| {
        window.invalidate_view_cache(root.entity_id());
        window.draw(cx).clear(cx);
        root.read(cx).pane_render_counts(cx)
    })
    .unwrap()
}

#[gpui::test]
fn a_dev_token_edit_lands_on_the_next_frame(cx: &mut TestAppContext) {
    if std::env::var_os(ALONE).is_none() {
        return;
    }
    let b = Browser::open(cx);
    let tab = b.new_tab(cx, "https://second.test/");
    b.settle_rows(cx);
    let row = tab_row_selector(&tab);
    let view = b.handle.entity(cx).unwrap().entity_id();
    let tabs = tab_ids(&b);
    let accent = RgbaColor::rgba8(255, 0, 0, 1.0);
    assert_ne!(b.view(cx, |view| view.look.p.accent), hsla(accent));
    let before = b.drawn(cx, row);
    assert_ne!(f32::from(before.size.height), ROW_HEIGHT);
    for _ in 0..4 {
        frame(&b, cx);
    }
    let warm = frame(&b, cx);
    assert_eq!(
        frame(&b, cx),
        warm,
        "an idle frame draws every pane from its cache"
    );

    ardia_theme::dev_tokens::apply_json(&format!(
        r##"{{"metrics.row_height": {ROW_HEIGHT}, "radius.chrome": 6, "radius.pinned": 15, "colors": {{"accent": "#FF0000"}}}}"##
    ))
    .expect("the dev tokens apply");
    cx.update(|cx| cx.hot_reload_windows());
    let reloaded = frame(&b, cx);
    let after = VisualTestContext::from_window(b.handle.into(), cx)
        .debug_bounds(row)
        .expect("the row is drawn on the reloaded frame");
    assert_eq!(crate::sidebar::row_look::chrome_radius(), 6.0);
    assert_eq!(crate::sidebar::row_look::close_radius(), 3.0);
    assert_eq!(crate::sidebar::strip_layout::tab_radius(), 6.0);
    assert_eq!(
        crate::sidebar::tile_transition::sidebar_frame(52.0).radius,
        15.0
    );
    ardia_theme::dev_tokens::reset();

    assert_eq!(f32::from(after.size.height), ROW_HEIGHT);
    assert_eq!(b.view(cx, |view| view.look.p.accent), hsla(accent));
    let [sidebar, card, _] = reloaded;
    assert!(
        sidebar.0 > warm[0].0 && card.0 > warm[1].0,
        "the panes redraw"
    );
    assert!(
        sidebar.1 > warm[0].1,
        "the sidebar redraws its cached parts"
    );
    assert_eq!(b.handle.entity(cx).unwrap().entity_id(), view);
    assert_eq!(tab_ids(&b), tabs);
    assert_eq!(b.active(), tab);
}
