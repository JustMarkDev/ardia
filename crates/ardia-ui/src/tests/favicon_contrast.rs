use std::sync::Arc;

use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::{TestAppContext, VisualTestContext};

use super::support::Browser;

fn favicon_png(paint: impl Fn(f32, f32) -> [u8; 4]) -> Arc<gpui::RenderImage> {
    let pixels = image::RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba(paint(x as f32 - 15.5, y as f32 - 15.5))
    });
    crate::primitives::favicon::favicon_from_rgba(pixels)
}

fn dark_glyph() -> Arc<gpui::RenderImage> {
    favicon_png(|dx, dy| {
        let radius = (dx * dx + dy * dy).sqrt();
        if radius < 14.0 && (radius > 9.0 || dx.abs() < 3.0) {
            [12, 12, 14, 255]
        } else {
            [0, 0, 0, 0]
        }
    })
}

fn colourful() -> Arc<gpui::RenderImage> {
    favicon_png(|dx, dy| {
        if dx.abs() > 14.0 || dy.abs() > 11.0 {
            [0, 0, 0, 0]
        } else if dx > -5.0 && dx < 7.0 && dy.abs() < (7.0 - dx) * 0.6 {
            [255, 255, 255, 255]
        } else {
            [255, 0, 0, 255]
        }
    })
}

fn sidebar_with(
    cx: &mut TestAppContext,
    appearance: &str,
    image: Arc<gpui::RenderImage>,
    loaded: bool,
) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", appearance)
                .set("fadeUnloadedTabs", true),
            from_sync: false,
        },
    );
    let icon = "https://icons.example/contrast.png";
    browser.host.set_favicon_image(icon, image);
    let tab = browser.new_tab(cx, "https://contrast.example/");
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                title: Some("Contrast".into()),
                favicon: Some(Some(icon.to_owned())),
                engine_tab_id: loaded.then(|| Some("engine-contrast".to_owned())),
                ..Default::default()
            },
        },
    );
    let other = browser.new_tab(cx, "https://other.example/");
    browser.act(cx, Action::ActivateTab { tab: other });
    if !loaded {
        browser.act(
            cx,
            Action::SleepTabs {
                tabs: vec![tab.clone()],
            },
        );
        let state = browser.state();
        let marks = crate::sidebar::row_look::row_marks(
            &state,
            state.tab(tab.as_str()).expect("the slept tab"),
        );
        assert!(marks.faded, "an unloaded tab fades");
    }
    browser.settle_rows(cx);
    browser.redraw(cx);
    (browser, tab)
}

fn drawn(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.run_until_parked();
    visual.update(|window, _| window.debug_bounds(selector))
}

#[gpui::test]
fn a_dark_favicon_on_a_dark_sidebar_sits_on_a_chip_loaded_and_unloaded(cx: &mut TestAppContext) {
    for loaded in [true, false] {
        let (browser, tab) = sidebar_with(cx, "dark", dark_glyph(), loaded);
        let icon = drawn(&browser, cx, &format!("tab-icon:{}", tab.as_str()))
            .expect("the row's icon is drawn");
        let chip = drawn(&browser, cx, "favicon-chip")
            .unwrap_or_else(|| panic!("a chip lifts the dark favicon (loaded: {loaded})"));
        assert!(
            chip.contains(&icon.center()) && chip.size.width > icon.size.width,
            "the chip sits just around the favicon: {chip:?} vs {icon:?}"
        );
    }
}

#[gpui::test]
fn colourful_favicons_and_light_sidebars_draw_no_chip(cx: &mut TestAppContext) {
    for (appearance, image) in [
        ("dark", colourful()),
        ("light", colourful()),
        ("light", dark_glyph()),
    ] {
        for loaded in [true, false] {
            let (browser, _) = sidebar_with(cx, appearance, Arc::clone(&image), loaded);
            assert!(
                drawn(&browser, cx, "favicon-chip").is_none(),
                "{appearance} sidebar, loaded: {loaded}"
            );
        }
    }
}
