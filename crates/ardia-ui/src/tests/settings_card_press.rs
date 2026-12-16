use std::sync::Arc;

use ardia_state::model::TabLayout;
use ardia_state::windows::WindowKind;
use gpui::{
    AnyWindowHandle, Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};

use super::support::{InWindow, OpenWindow};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::panes::PICTURE_PRESS_SCALE;
use crate::settings::rows;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

const TOLERANCE: f32 = 0.05;

fn selected_layout_picture(cx: &mut TestAppContext) -> (AnyWindowHandle, &'static str) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let selected = match host.store().snapshot().settings.tab_layout {
        TabLayout::Top => "card:tabs.layout:top:picture",
        TabLayout::Sidebar => "card:tabs.layout:sidebar:picture",
    };
    let shared: Arc<dyn UiHost> = host;
    let handle: WindowHandle<SettingsWindowView> = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast()
        .expect("a settings window");
    let pane = rows::find("tabs.layout").expect("the tab layout row").pane;
    handle.with_view(cx, |view, _, cx| view.go_to(pane, cx));
    cx.run_until_parked();
    (handle.into(), selected)
}

fn picture_bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> Bounds<Pixels> {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
}

fn painted_width(cx: &mut TestAppContext, window: AnyWindowHandle, picture: Bounds<Pixels>) -> f32 {
    cx.in_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let center = picture.center();
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                let bounds = quad.bounds;
                let x = (bounds.origin.x.0 + bounds.size.width.0 / 2.0) / scale;
                let y = (bounds.origin.y.0 + bounds.size.height.0 / 2.0) / scale;
                (x - f32::from(center.x)).abs() < 0.5
                    && (y - f32::from(center.y)).abs() < 0.5
                    && bounds.size.width.0 / scale <= f32::from(picture.size.width) + TOLERANCE
            })
            .map(|quad| quad.bounds.size.width.0 / scale)
            .fold(0.0, f32::max)
    })
}

fn hold(cx: &mut TestAppContext, window: AnyWindowHandle, picture: Bounds<Pixels>) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_move(picture.center(), None, Modifiers::none());
    visual.simulate_mouse_down(picture.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn release(cx: &mut TestAppContext, window: AnyWindowHandle, picture: Bounds<Pixels>) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_up(picture.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn the_selected_settings_card_presses_like_the_others_and_rests_under_reduce_motion(
    cx: &mut TestAppContext,
) {
    let (window, selected) = selected_layout_picture(cx);
    let picture = picture_bounds(cx, window, selected);
    let rest = painted_width(cx, window, picture);
    assert!(
        (rest - f32::from(picture.size.width)).abs() < TOLERANCE,
        "the selected picture paints at its laid out width {}, got {rest}",
        f32::from(picture.size.width)
    );

    hold(cx, window, picture);
    let pressed = painted_width(cx, window, picture);
    let wanted = rest * PICTURE_PRESS_SCALE;
    assert!(
        (pressed - wanted).abs() < TOLERANCE,
        "the held selected card shrinks to {wanted}, got {pressed} (rest {rest})"
    );
    release(cx, window, picture);
    let released = painted_width(cx, window, picture);
    assert!(
        (released - rest).abs() < TOLERANCE,
        "the card returns to {rest} on release, got {released}"
    );

    cx.update(|cx| cx.set_reduce_motion(true));
    hold(cx, window, picture);
    let still = painted_width(cx, window, picture);
    release(cx, window, picture);
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        (still - rest).abs() < TOLERANCE,
        "Reduce Motion keeps the held card at {rest}, got {still}"
    );
}
