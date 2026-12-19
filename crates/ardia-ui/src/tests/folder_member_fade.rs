use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::{TabLayout, TabPin, TileFolder};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::{Browser, InWindow};
use crate::sidebar::{folders, motion_clock, row_look};

const FOLDER: &str = "fade-folder";
const ICON: &str = "https://icons.example/folder-member.png";

struct Members {
    live: TabId,
    asleep: TabId,
    closed: TabId,
    outside: TabId,
}

fn red_icon() -> Arc<gpui::RenderImage> {
    crate::primitives::favicon::favicon_from_rgba(image::RgbaImage::from_pixel(
        16,
        16,
        image::Rgba([230, 40, 40, 255]),
    ))
}

fn glyph_icon(ink: [u8; 3]) -> Arc<gpui::RenderImage> {
    crate::primitives::favicon::favicon_from_rgba(image::RgbaImage::from_fn(32, 32, |x, y| {
        let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
        let radius = (dx * dx + dy * dy).sqrt();
        if radius < 14.0 && (radius > 9.0 || dx.abs() < 3.0) {
            image::Rgba([ink[0], ink[1], ink[2], 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    }))
}

fn folder_with_quiet_members(
    cx: &mut TestAppContext,
    appearance: &str,
    layout: TabLayout,
) -> (Browser, Members) {
    folder_drawing(cx, appearance, layout, red_icon())
}

fn folder_drawing(
    cx: &mut TestAppContext,
    appearance: &str,
    layout: TabLayout,
    icon: Arc<gpui::RenderImage>,
) -> (Browser, Members) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("appearance", appearance)
            .set("fadeUnloadedTabs", true),
    );
    browser.host.set_favicon_image(ICON, icon);
    let outside = browser.active();
    let tabs: Vec<TabId> = [
        "https://live.example/",
        "https://asleep.example/",
        "https://closed.example/",
    ]
    .iter()
    .map(|url| browser.new_tab(cx, url))
    .collect();
    for tab in &tabs {
        browser.update_page(
            cx,
            tab,
            PageUpdate {
                favicon: Some(Some(ICON.to_owned())),
                ..Default::default()
            },
        );
    }
    browser.pin_tabs(
        cx,
        tabs.clone(),
        Some(TabPin::Tile {
            folder: Some(TileFolder {
                id: FOLDER.into(),
                name: "Fade".into(),
                renamed_at: None,
            }),
        }),
    );
    let members = Members {
        live: tabs[0].clone(),
        asleep: tabs[1].clone(),
        closed: tabs[2].clone(),
        outside,
    };
    browser.activate_tab(cx, &members.outside);
    browser.sleep_tabs(cx, vec![members.asleep.clone()]);
    browser.act(
        cx,
        Action::UnloadTopApp {
            tab: members.closed.clone(),
        },
    );
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout,
        },
    );
    browser.settle_rows(cx);
    browser.redraw(cx);
    let state = browser.state();
    let faded =
        |tab: &TabId| row_look::row_marks(&state, state.tab(tab.as_str()).expect("member")).faded;
    assert!(
        !faded(&members.live),
        "{appearance}: the live member is not unloaded"
    );
    assert!(
        faded(&members.asleep),
        "{appearance}: the sleeping member is unloaded"
    );
    assert!(
        faded(&members.closed),
        "{appearance}: the closed member is unloaded"
    );
    (browser, members)
}

fn icon_opacity(browser: &Browser, cx: &mut TestAppContext, selector: String) -> f32 {
    let bounds = browser
        .bounds(cx, Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let at = bounds.center().scale(scale);
        window
            .rendered_scene()
            .flatten_groups()
            .polychrome_sprites
            .iter()
            .filter(|sprite| sprite.bounds.contains(&at))
            .map(|sprite| sprite.opacity)
            .next_back()
            .unwrap_or_else(|| panic!("{selector} paints its favicon"))
    })
}

fn assert_quiet_members_fade(
    browser: &Browser,
    cx: &mut TestAppContext,
    members: &Members,
    label: &str,
    selector: impl Fn(&TabId) -> String,
) {
    let live = icon_opacity(browser, cx, selector(&members.live));
    let asleep = icon_opacity(browser, cx, selector(&members.asleep));
    let closed = icon_opacity(browser, cx, selector(&members.closed));
    assert!(live > 0.0, "{label}: the live member's icon is painted");
    let expected = live * row_look::SLEEPING_ICON_OPACITY;
    for (what, opacity) in [("sleeping", asleep), ("closed", closed)] {
        assert!(
            (opacity - expected).abs() < 1e-3,
            "{label}: the {what} member's icon draws at {opacity}, expected the unloaded fade {expected} (live {live})"
        );
    }
}

#[gpui::test]
fn closed_and_sleeping_top_apps_fade_in_a_closed_folder_tile(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let (browser, members) = folder_with_quiet_members(cx, appearance, TabLayout::Sidebar);
        assert_quiet_members_fade(
            &browser,
            cx,
            &members,
            &format!("{appearance} folder tile"),
            |tab| format!("folder-mosaic-icon:{}", tab.as_str()),
        );
    }
}

#[gpui::test]
fn closed_and_sleeping_top_apps_fade_in_an_open_folder_panel(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let (browser, members) = folder_with_quiet_members(cx, appearance, TabLayout::Sidebar);
        motion_clock::step_by_hand();
        folders::toggle_folder_panel(
            browser.window.clone(),
            FOLDER.into(),
            Some(members.outside.clone()),
        );
        motion_clock::advance(Duration::from_secs(2));
        browser.redraw(cx);
        assert_quiet_members_fade(
            &browser,
            cx,
            &members,
            &format!("{appearance} folder panel"),
            |tab| format!("folder-member-icon:{}", tab.as_str()),
        );
        folders::close_folder_panel();
        motion_clock::run_freely();
    }
}

#[gpui::test]
fn closed_and_sleeping_top_apps_fade_in_a_horizontal_folder_cell(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let (browser, members) = folder_with_quiet_members(cx, appearance, TabLayout::Top);
        assert_quiet_members_fade(
            &browser,
            cx,
            &members,
            &format!("{appearance} horizontal folder"),
            |tab| format!("strip-mosaic-icon:{}", tab.as_str()),
        );
    }
}

#[gpui::test]
fn a_closed_top_app_fades_in_the_horizontal_dock(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open(cx);
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("fadeUnloadedTabs", true),
        );
        browser.host.set_favicon_image(ICON, red_icon());
        let outside = browser.active();
        let tiles: Vec<TabId> = ["https://live.example/", "https://closed.example/"]
            .iter()
            .map(|url| browser.new_tab(cx, url))
            .collect();
        for tab in &tiles {
            browser.update_page(
                cx,
                tab,
                PageUpdate {
                    favicon: Some(Some(ICON.to_owned())),
                    ..Default::default()
                },
            );
        }
        browser.pin_tabs(cx, tiles.clone(), Some(TabPin::TILE));
        browser.activate_tab(cx, &outside);
        browser.act(
            cx,
            Action::UnloadTopApp {
                tab: tiles[1].clone(),
            },
        );
        browser.set_tab_layout(cx, TabLayout::Top);
        browser.settle_rows(cx);
        browser.redraw(cx);
        let live = icon_opacity(&browser, cx, format!("strip-pin-icon:{}", tiles[0]));
        let closed = icon_opacity(&browser, cx, format!("strip-pin-icon:{}", tiles[1]));
        let expected = live * row_look::SLEEPING_ICON_OPACITY;
        assert!(
            live > 0.0 && (closed - expected).abs() < 1e-3,
            "{appearance}: a closed dock Top App draws at {closed}, expected {expected} (live {live})"
        );
    }
}

fn chips_drawn(browser: &Browser, cx: &mut TestAppContext) -> usize {
    browser.redraw(cx);
    cx.in_window(browser.handle.into(), |_, window, _| {
        window.debug_bounds_count("favicon-chip")
    })
}

fn blending_glyphs() -> [(&'static str, Arc<gpui::RenderImage>); 2] {
    [
        ("dark", glyph_icon([12, 12, 14])),
        ("light", glyph_icon([244, 244, 246])),
    ]
}

#[gpui::test]
fn folder_members_that_blend_into_the_sidebar_sit_on_contrast_chips(cx: &mut TestAppContext) {
    for (appearance, icon) in blending_glyphs() {
        let (browser, members) = folder_drawing(cx, appearance, TabLayout::Sidebar, icon);
        let tile = chips_drawn(&browser, cx);
        assert_eq!(
            tile, 3,
            "{appearance}: each member of the closed folder tile sits on a chip like a standalone Top App"
        );
        motion_clock::step_by_hand();
        folders::toggle_folder_panel(browser.window.clone(), FOLDER.into(), Some(members.outside));
        motion_clock::advance(Duration::from_secs(2));
        assert_eq!(
            chips_drawn(&browser, cx),
            tile + 3,
            "{appearance}: each member row of the open folder panel sits on a chip"
        );
        folders::close_folder_panel();
        motion_clock::run_freely();
    }
}

#[gpui::test]
fn horizontal_folder_members_that_blend_into_the_strip_sit_on_contrast_chips(
    cx: &mut TestAppContext,
) {
    for (appearance, icon) in blending_glyphs() {
        let (browser, _) = folder_drawing(cx, appearance, TabLayout::Top, icon);
        assert_eq!(
            chips_drawn(&browser, cx),
            3,
            "{appearance}: each member of the horizontal folder cell sits on a chip"
        );
    }
}

#[gpui::test]
fn a_sleeping_top_app_letter_face_fades_in_the_horizontal_dock(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open(cx);
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("minimalismMode", true)
                .set("minimalismPinnedIcons", "letters"),
        );
        let outside = browser.active();
        let tiles: Vec<TabId> = ["https://live.example/", "https://asleep.example/"]
            .iter()
            .map(|url| browser.new_tab(cx, url))
            .collect();
        browser.pin_tabs(cx, tiles.clone(), Some(TabPin::TILE));
        browser.activate_tab(cx, &outside);
        browser.sleep_tabs(cx, vec![tiles[1].clone()]);
        browser.set_tab_layout(cx, TabLayout::Top);
        browser.settle_rows(cx);
        browser.redraw(cx);
        let state = browser.state();
        assert!(
            state
                .tab(tiles[1].as_str())
                .is_some_and(|tab| tab.page.is_asleep()),
            "{appearance}: the slept Top App is asleep"
        );
        let shown = |cx: &mut TestAppContext, tab: &TabId, what: &str| {
            browser
                .bounds(
                    cx,
                    Box::leak(format!("strip-pin-letters{what}:{}", tab.as_str()).into_boxed_str()),
                )
                .is_some()
        };
        assert!(
            shown(cx, &tiles[0], "") && shown(cx, &tiles[1], ""),
            "{appearance}: both dock Top Apps draw letter faces"
        );
        assert!(
            shown(cx, &tiles[1], "-asleep") && !shown(cx, &tiles[0], "-asleep"),
            "{appearance}: only the sleeping dock letter face fades, like the sidebar's letter tiles"
        );
    }
}

#[gpui::test]
fn horizontal_folder_members_stay_in_two_rows_at_fractional_scale(cx: &mut TestAppContext) {
    let (browser, members) = folder_with_quiet_members(cx, "light", TabLayout::Top);
    browser.visual(cx).simulate_scale_factor_change(2.0);
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.2)),
    );
    browser.redraw(cx);
    let mut cells = [&members.live, &members.asleep, &members.closed]
        .map(|tab| browser.drawn(cx, super::support::tab_selector("strip-mosaic-icon", tab)));
    cells.sort_by_key(|cell| cell.top());
    assert_eq!(cells[0].top(), cells[1].top());
    assert_ne!(cells[0].left(), cells[1].left());
    assert!(cells[1].bottom() <= cells[2].top());
}

#[gpui::test]
fn horizontal_dock_uses_drag_pitch_through_the_last_tile(cx: &mut TestAppContext) {
    use crate::sidebar::strip_layout::DOCK_PITCH;

    let browser = Browser::open(cx);
    let tiles: Vec<_> = (0..5)
        .map(|i| browser.new_tab(cx, &format!("https://dock-{i}.example/")))
        .collect();
    browser.pin_tabs(cx, tiles.clone(), Some(TabPin::TILE));
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.settle_rows(cx);
    for style in ["classic", "glass"] {
        for scale in [1.0_f32, 1.25, 1.5] {
            browser.patch(
                cx,
                SettingsPatch::new()
                    .set("interfaceScale", scale as f64)
                    .set("interfaceStyle", style),
            );
            browser.redraw(cx);
            let left = |tab| {
                browser
                    .drawn(cx, super::support::tab_selector("strip-pin", tab))
                    .left()
            };
            let mut positions = tiles.iter().map(left);
            let first = positions.next().unwrap();
            for (i, at) in positions.enumerate() {
                let actual = f32::from(at - first);
                let expected = (i + 1) as f32 * scale * DOCK_PITCH;
                assert!(
                    (actual - expected).abs() <= 1.,
                    "{style} at {scale}: {actual} vs {expected}"
                );
            }
        }
    }
}
