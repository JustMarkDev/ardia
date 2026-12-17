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

fn both_styles() -> Vec<AppIconChoice> {
    ["Default", "Midnight", "Mono"]
        .into_iter()
        .flat_map(|name| {
            [false, true].map(|flat| AppIconChoice {
                id: format!("{}{}", name.to_lowercase(), if flat { "-flat" } else { "" }),
                name: name.into(),
                flat,
                preview: None,
            })
        })
        .collect()
}

#[gpui::test]
fn each_app_icon_style_gets_its_own_labelled_row(cx: &mut TestAppContext) {
    let (host, handle) = open_settings(cx);
    host.stage(|staged| staged.app_icons = both_styles());
    handle
        .update(cx, |view, _, cx| {
            view.refresh_system();
            view.go_to(Pane::Appearance, cx)
        })
        .expect("settings window");
    cx.run_until_parked();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let glass = visual
        .debug_bounds("app-icon-style:glass")
        .expect("a Liquid Glass row");
    let painted = visual
        .debug_bounds("app-icon-style:painted")
        .expect("a Painted row");
    assert!(painted.top() >= glass.bottom(), "{glass:?} {painted:?}");
    let first_glass = visual.debug_bounds("app-icon:default").expect("glass icon");
    let first_painted = visual
        .debug_bounds("app-icon:default-flat")
        .expect("painted icon");
    assert!(glass.contains(&first_glass.center()));
    assert!(painted.contains(&first_painted.center()));
    assert!(
        first_glass.top() > glass.top(),
        "the glass row has no label above it"
    );
    assert!(
        first_painted.top() > painted.top(),
        "the painted row has no label above it"
    );
}

#[test]
fn a_white_icon_under_the_header_keeps_the_dark_title_readable() {
    use crate::primitives::edge_fade::scrim_alpha_at;
    use crate::primitives::tokens::line_height;
    use ardia_theme::color::RgbaColor;
    let p = crate::look::Look::new(
        &ardia_state::BrowserState::default(),
        "settings",
        gpui::WindowAppearance::Dark,
    )
    .p;
    let rgba = |color: gpui::Hsla, alpha: f32| {
        let c = color.to_rgb();
        RgbaColor::new(c.r, c.g, c.b, alpha)
    };
    let titlebar = crate::settings::TITLEBAR;
    let half = line_height::title() / 2. / titlebar;
    for step in 0..=10 {
        let fraction = 0.5 - half + 2. * half * step as f32 / 10.;
        let scrim = rgba(p.canvas(), scrim_alpha_at(fraction, false));
        let behind = scrim.over(RgbaColor::WHITE);
        let ratio = rgba(p.text, 1.).over(behind).contrast_ratio(behind);
        assert!(
            ratio >= 4.5,
            "title at {:.0} of {titlebar} reads at {ratio:.2}:1 over a white icon",
            fraction * titlebar
        );
    }
}
