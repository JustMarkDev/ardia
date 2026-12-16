use std::sync::Arc;

use gpui::{TestAppContext, WindowHandle};

use super::support::open_settings;
use crate::host::AppIconChoice;
use crate::settings::SettingsWindowView;
use crate::settings::rows::{self, Pane};

fn default_icon_drawn_as(pixels: u8) -> AppIconChoice {
    AppIconChoice {
        id: "default".into(),
        name: "Default".into(),
        flat: false,
        preview: Some(Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            vec![pixels],
        ))),
    }
}

fn shown_default_icon(
    handle: &WindowHandle<SettingsWindowView>,
    cx: &mut TestAppContext,
) -> Vec<u8> {
    handle
        .update(cx, |view, _, _| {
            view.app_icons()
                .iter()
                .find(|choice| choice.id == "default")
                .and_then(|choice| choice.preview.as_ref())
                .map(|preview| preview.bytes.clone())
                .expect("a Default preview")
        })
        .expect("settings window")
}

#[gpui::test]
fn the_default_icon_preview_follows_the_tint_both_ways_without_reopening_settings(
    cx: &mut TestAppContext,
) {
    let (host, handle) = open_settings(cx);
    host.stage(|staged| staged.app_icons = vec![default_icon_drawn_as(1)]);
    assert_eq!(
        rows::find("appearance.appIcon")
            .expect("the App Icon row")
            .pane,
        Pane::Appearance
    );
    handle
        .update(cx, |view, _, cx| view.go_to(Pane::Appearance, cx))
        .expect("settings window");
    cx.run_until_parked();
    assert_eq!(shown_default_icon(&handle, cx), vec![1]);

    host.stage(|staged| staged.app_icons = vec![default_icon_drawn_as(2)]);
    cx.run_until_parked();
    assert_eq!(
        shown_default_icon(&handle, cx),
        vec![2],
        "turning the tint off shows the neutral Default preview"
    );

    host.stage(|staged| staged.app_icons = vec![default_icon_drawn_as(3)]);
    cx.run_until_parked();
    assert_eq!(
        shown_default_icon(&handle, cx),
        vec![3],
        "turning it back on shows the tinted preview again"
    );
}
