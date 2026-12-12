use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use gpui::{
    AppContext as _, Bounds, Rgba, TestAppContext, VisualTestContext, WindowBackgroundAppearance,
    WindowHandle, point, px,
};

use super::support::Browser;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::window::backdrop::BackdropDriver;
use crate::window::backdrop_fallback::FallbackBackdrop;
use crate::{OpenWindowTarget, UiHost, open_little_ardia_window, open_settings_window};

const GREEN: Rgba = Rgba {
    r: 0.239,
    g: 0.741,
    b: 0.471,
    a: 1.0,
};

const BLUE: Rgba = Rgba {
    r: 0.165,
    g: 0.357,
    b: 0.863,
    a: 1.0,
};

fn green_space(host: &MockUiHost, appearance: &str) {
    grainy_green_space(host, appearance, 0.0);
}

fn grainy_green_space(host: &MockUiHost, appearance: &str, grain: f32) {
    grainy_space(host, appearance, grain, GREEN, GREEN);
}

fn grainy_gradient_space(host: &MockUiHost, appearance: &str, grain: f32) {
    grainy_space(host, appearance, grain, GREEN, BLUE);
}

fn grainy_space(host: &MockUiHost, appearance: &str, grain: f32, first: Rgba, second: Rgba) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("appearance", appearance)
            .set("spacesFollowAppearance", false),
        from_sync: false,
    });
    let start = serde_json::json!({"a": 1, "r": first.r, "g": first.g, "b": first.b});
    let end = serde_json::json!({"a": 1, "r": second.r, "g": second.g, "b": second.b});
    let theme: Arc<ardia_theme::ProfileTheme> = Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 90, "grain": grain, "intensity": 1, "mode": appearance, "texture": "grain", "translucency": 0,
            "stops": [
                {"color": start, "x": 0.1, "y": 0.5},
                {"color": end, "x": 0.9, "y": 0.5}
            ]
        }))
        .expect("a profile theme"),
    );
    let profiles: Vec<ProfileId> = host.store().snapshot().profile_order.to_vec();
    for profile in profiles {
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::clone(&theme))),
                ..Default::default()
            },
        });
    }
}

fn appearance(host: &MockUiHost, appearance: &str) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("appearance", appearance)
            .set("spacesFollowAppearance", false),
        from_sync: false,
    });
}

fn draw<V: 'static + gpui::Render>(handle: WindowHandle<V>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .expect("the window is open");
    cx.run_until_parked();
}

struct Painted {
    backdrop: Option<FallbackBackdrop>,
    image: Option<Arc<gpui::RenderImage>>,
    lowest: Option<(Bounds<gpui::ScaledPixels>, bool)>,
    images: Vec<Bounds<gpui::ScaledPixels>>,
    grain: Option<crate::window::backdrop_fallback::GrainKey>,
    frame: Bounds<gpui::Pixels>,
    scale: f32,
}

fn painted<V: 'static + gpui::Render>(
    handle: WindowHandle<V>,
    cx: &mut TestAppContext,
    driver: fn(&V) -> &BackdropDriver,
) -> Painted {
    draw(handle, cx);
    handle
        .update(cx, |view, window, _| {
            let driver = driver(view);
            let scene = window.rendered_scene().flatten_groups();
            let lowest = scene
                .quads
                .iter()
                .map(|quad| (quad.order, quad.bounds, false))
                .chain(
                    scene
                        .polychrome_sprites
                        .iter()
                        .map(|sprite| (sprite.order, sprite.bounds, true)),
                )
                .min_by_key(|(order, _, _)| *order)
                .map(|(_, bounds, image)| (bounds, image));
            Painted {
                backdrop: driver.fallback_backdrop(window),
                image: driver.fallback_image().cloned(),
                lowest,
                images: scene
                    .polychrome_sprites
                    .iter()
                    .map(|sprite| sprite.bounds)
                    .collect(),
                grain: driver.fallback_grain().map(|(key, _)| key),
                frame: Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()),
                scale: window.scale_factor(),
            }
        })
        .expect("the window is open")
}

fn near(a: Bounds<gpui::ScaledPixels>, b: Bounds<gpui::ScaledPixels>) -> bool {
    [
        (a.origin.x.0, b.origin.x.0),
        (a.origin.y.0, b.origin.y.0),
        (a.size.width.0, b.size.width.0),
        (a.size.height.0, b.size.height.0),
    ]
    .iter()
    .all(|(x, y)| (x - y).abs() < 1.5)
}

fn frame_size(painted: &Painted) -> [f32; 2] {
    [
        f32::from(painted.frame.size.width).round().max(1.0),
        f32::from(painted.frame.size.height).round().max(1.0),
    ]
}

fn pixel(image: &gpui::RenderImage, at: [f32; 2], size: [f32; 2]) -> Rgba {
    let raster = image.size(0);
    let (columns, rows) = (raster.width.0 as usize, raster.height.0 as usize);
    let border = crate::window::backdrop_fallback::RASTER_BORDER as usize;
    let inside = |at: f32, side: f32, count: usize| {
        let interior = count - 2 * border;
        border + ((at / side * interior as f32) as usize).min(interior - 1)
    };
    let column = inside(at[0], size[0], columns);
    let row = inside(at[1], size[1], rows);
    let bytes = image.as_bytes(0).expect("one frame");
    let index = (row * columns + column) * 4;
    let unit = |byte: u8| f32::from(byte) / 255.0;
    Rgba {
        r: unit(bytes[index + 2]),
        g: unit(bytes[index + 1]),
        b: unit(bytes[index]),
        a: unit(bytes[index + 3]),
    }
}

fn assert_fallback_under_everything(painted: &Painted, what: &str) -> FallbackBackdrop {
    let backdrop = painted
        .backdrop
        .unwrap_or_else(|| panic!("{what} without native materials paints a backdrop of its own"));
    let image = painted
        .image
        .as_ref()
        .unwrap_or_else(|| panic!("{what} rasterizes its backdrop"));
    let full = painted.frame.scale(painted.scale);
    let (lowest, is_image) = painted
        .lowest
        .unwrap_or_else(|| panic!("{what} paints something"));
    assert!(
        is_image && near(lowest, full),
        "{what} paints its backdrop image across the window beneath everything else, not {lowest:?}"
    );
    let size = frame_size(painted);
    let expected = crate::content::drag_card::bgra_from_rgba(backdrop.raster(size));
    assert_eq!(
        image.as_bytes(0),
        Some(expected.as_raw().as_slice()),
        "{what} paints the raster of the backdrop it is showing"
    );
    let bytes = image.as_bytes(0).expect("one frame");
    assert!(
        bytes.chunks(4).all(|pixel| pixel[3] == 255),
        "{what}'s backdrop is opaque everywhere"
    );
    for at in [[0.0, 0.0], [size[0] / 2.0, size[1] / 2.0], size] {
        let shown = pixel(image, at, size);
        let wanted = backdrop.color_at(at, size);
        assert!(
            (shown.r - wanted.r).abs() < 0.03
                && (shown.g - wanted.g).abs() < 0.03
                && (shown.b - wanted.b).abs() < 0.03,
            "{what}'s backdrop at {at:?} is {shown:?}, not {wanted:?}"
        );
    }
    backdrop
}

fn assert_no_fallback(painted: &Painted, what: &str) {
    assert!(
        painted.backdrop.is_none(),
        "{what} leaves the backdrop to the native materials"
    );
    assert!(painted.image.is_none(), "{what} keeps no backdrop raster");
    let full = painted.frame.scale(painted.scale);
    assert!(
        !painted.images.iter().any(|bounds| near(*bounds, full)),
        "{what} paints no image over the native backdrop"
    );
}

fn little_ardia(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> WindowHandle<LittleArdiaWindowView> {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    prepare(&host);
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| {
            open_little_ardia_window(
                shared,
                OpenWindowTarget {
                    window_id: id,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<LittleArdiaWindowView>()
        .expect("a little ardia window");
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("open");
    cx.run_until_parked();
    handle
}

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> WindowHandle<SettingsWindowView> {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    prepare(&host);
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("open");
    cx.run_until_parked();
    handle
}

fn browser_driver(view: &crate::BrowserWindowView) -> &BackdropDriver {
    view.backdrop()
}

fn little_driver(view: &LittleArdiaWindowView) -> &BackdropDriver {
    &view.backdrop
}

fn settings_driver(view: &SettingsWindowView) -> &BackdropDriver {
    &view.backdrop
}

#[test]
fn chrome_windows_ask_for_glass_only_where_the_platform_draws_it() {
    let options = crate::window::window_options(crate::window::WindowSpec {
        bounds: Bounds::default(),
        class: crate::window::WindowClass::Main,
        title: "Ardia",
        lights: point(px(18.), px(23.)),
        min: gpui::size(px(500.), px(400.)),
        background: false,
        host_window: None,
        resizable: true,
        deep_color: false,
    });
    let expected = if cfg!(target_os = "macos") {
        WindowBackgroundAppearance::LiquidGlass
    } else {
        WindowBackgroundAppearance::Opaque
    };
    assert_eq!(options.window_background, expected);
    assert_eq!(crate::window::chrome_background(), expected);
}

#[gpui::test]
fn a_light_browser_window_paints_an_opaque_light_backdrop_without_native_materials(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| appearance(host, "light"));
    let painted = painted(browser.handle, cx, browser_driver);
    let backdrop = assert_fallback_under_everything(&painted, "a light browser window");
    assert!(!backdrop.dark());
    assert!(!browser.view(cx, |view| view.look().dark));
    assert!(backdrop.material().r > 0.8, "{:?}", backdrop.material());
}

#[gpui::test]
fn a_dark_browser_window_paints_an_opaque_dark_backdrop_without_native_materials(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| appearance(host, "dark"));
    let painted = painted(browser.handle, cx, browser_driver);
    let backdrop = assert_fallback_under_everything(&painted, "a dark browser window");
    assert!(backdrop.dark());
    assert!(browser.view(cx, |view| view.look().dark));
    assert!(backdrop.material().r < 0.3, "{:?}", backdrop.material());
}

#[gpui::test]
fn a_themed_space_paints_its_gradient_behind_the_chrome(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| green_space(host, "dark"));
    let painted = painted(browser.handle, cx, browser_driver);
    let backdrop = assert_fallback_under_everything(&painted, "a themed browser window");
    assert!(
        !backdrop.gradients.is_empty(),
        "the space theme sets the backdrop gradients"
    );
    let size = frame_size(&painted);
    let image = painted.image.as_ref().expect("a raster");
    let shown = pixel(image, [size[0] / 2.0, size[1] / 2.0], size);
    let base = backdrop.base_gradient(size);
    assert!(
        base.colors()
            .iter()
            .all(|stop| (stop.r - GREEN.r).abs() < 0.02
                && (stop.g - GREEN.g).abs() < 0.02
                && (stop.b - GREEN.b).abs() < 0.02
                && stop.a > 0.0),
        "the gradient carries the space's green: {base:?}"
    );
    let tint = browser.view(cx, |view| view.look().theme.window_tint[0]);
    assert!(
        (shown.r - tint.r).abs() < 0.03
            && (shown.g - tint.g).abs() < 0.03
            && (shown.b - tint.b).abs() < 0.03,
        "the painted backdrop composites to the theme's own window tint, which its text contrast is \
         chosen against: painted {shown:?}, tint {tint:?}"
    );
}

#[gpui::test]
fn an_inactive_browser_window_keeps_its_opaque_backdrop(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    let painted = painted(browser.handle, cx, browser_driver);
    let backdrop = assert_fallback_under_everything(&painted, "an inactive browser window");
    assert!(
        !backdrop.active,
        "the backdrop follows the window's key state"
    );
}

#[gpui::test]
fn a_browser_window_with_native_materials_paints_no_fallback(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| green_space(host, "dark"));
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_visual_effects(true);
    let painted = painted(browser.handle, cx, browser_driver);
    assert_no_fallback(&painted, "a browser window on macOS");
}

#[gpui::test]
fn little_ardia_paints_an_opaque_backdrop_without_native_materials(cx: &mut TestAppContext) {
    let handle = little_ardia(cx, |host| green_space(host, "light"));
    let painted = painted(handle, cx, little_driver);
    let backdrop = assert_fallback_under_everything(&painted, "Little Ardia");
    assert!(!backdrop.dark());
    assert!(!backdrop.gradients.is_empty());
}

#[gpui::test]
fn little_ardia_with_native_materials_paints_no_fallback(cx: &mut TestAppContext) {
    let handle = little_ardia(cx, |_| {});
    VisualTestContext::from_window(handle.into(), cx).set_composites_visual_effects(true);
    let painted = painted(handle, cx, little_driver);
    assert_no_fallback(&painted, "Little Ardia on macOS");
}

#[gpui::test]
fn settings_paints_an_opaque_backdrop_without_native_materials(cx: &mut TestAppContext) {
    let handle = settings(cx, |host| appearance(host, "dark"));
    let painted = painted(handle, cx, settings_driver);
    let backdrop = assert_fallback_under_everything(&painted, "Settings");
    assert!(backdrop.dark());
}

#[gpui::test]
fn settings_with_native_materials_paints_no_fallback(cx: &mut TestAppContext) {
    let handle = settings(cx, |host| appearance(host, "light"));
    VisualTestContext::from_window(handle.into(), cx).set_composites_visual_effects(true);
    let painted = painted(handle, cx, settings_driver);
    assert_no_fallback(&painted, "Settings on macOS");
}

fn grain_tiles_painted(painted: &Painted, side: f32) -> usize {
    painted
        .images
        .iter()
        .filter(|bounds| {
            (bounds.size.width.0 - side).abs() < 0.5 && (bounds.size.height.0 - side).abs() < 0.5
        })
        .count()
}

#[gpui::test]
fn a_grainy_theme_tiles_its_grain_over_the_fallback_backdrop(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open_with(cx, |host| grainy_green_space(host, appearance, 0.8));
        let painted = painted(browser.handle, cx, browser_driver);
        let backdrop = assert_fallback_under_everything(&painted, "a grainy browser window");
        assert!(backdrop.spec.grain_intensity > 0.0, "{appearance}");
        let key = painted
            .grain
            .unwrap_or_else(|| panic!("a {appearance} grainy window rasterizes its grain"));
        assert_eq!(key.dark, appearance == "dark");
        assert_eq!(key.texture, ardia_theme::GrainTexture::Grain);
        let points = key.texture.points();
        let side = points * painted.scale;
        assert!(
            (key.side as f32 - side).abs() <= 0.5,
            "the {appearance} grain tile is {} device pixels for {side}",
            key.side
        );
        let frame = painted.frame;
        let whole = (f32::from(frame.size.width) / points).floor()
            * (f32::from(frame.size.height) / points).floor();
        let tiles = grain_tiles_painted(&painted, side);
        assert!(
            tiles as f32 >= whole,
            "the {appearance} grain repeats at {points}pt across the window ({tiles} of {whole} whole tiles)"
        );
        let full = painted.frame.scale(painted.scale);
        assert!(
            painted
                .images
                .iter()
                .filter(|bounds| !near(**bounds, full))
                .all(|bounds| bounds.size.width.0 <= side + 0.5
                    && bounds.size.height.0 <= side + 0.5),
            "the {appearance} grain is never stretched past one tile"
        );
    }
}

#[gpui::test]
fn a_theme_without_grain_paints_no_grain(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open_with(cx, |host| green_space(host, appearance));
        let painted = painted(browser.handle, cx, browser_driver);
        let backdrop = assert_fallback_under_everything(&painted, "a smooth browser window");
        assert_eq!(backdrop.spec.grain_intensity, 0.0);
        assert!(painted.grain.is_none(), "{appearance}");
        let side = ardia_theme::grain::THEME_TILE_POINTS * painted.scale;
        assert_eq!(grain_tiles_painted(&painted, side), 0, "{appearance}");
    }
}

#[gpui::test]
fn a_grainy_window_with_native_materials_leaves_the_grain_to_them(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| grainy_green_space(host, "dark", 0.8));
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_visual_effects(true);
    let painted = painted(browser.handle, cx, browser_driver);
    assert_no_fallback(&painted, "a grainy browser window on macOS");
    assert!(painted.grain.is_none());
}

struct PanelScene {
    panel: Bounds<gpui::ScaledPixels>,
    window_frame: Bounds<gpui::ScaledPixels>,
    radius: f32,
    scale: f32,
    backdrop: Option<FallbackBackdrop>,
    image: Option<Arc<gpui::RenderImage>>,
    grain: Option<crate::window::backdrop_fallback::GrainKey>,
    window_raster: Option<gpui::PolychromeSprite>,
    sprites: Vec<gpui::PolychromeSprite>,
    fill_order: Option<u32>,
    opaque_quads: Vec<(u32, Bounds<gpui::ScaledPixels>)>,
}

fn inside(outer: Bounds<gpui::ScaledPixels>, inner: Bounds<gpui::ScaledPixels>) -> bool {
    inner.origin.x.0 >= outer.origin.x.0 - 0.5
        && inner.origin.y.0 >= outer.origin.y.0 - 0.5
        && inner.origin.x.0 + inner.size.width.0 <= outer.origin.x.0 + outer.size.width.0 + 0.5
        && inner.origin.y.0 + inner.size.height.0 <= outer.origin.y.0 + outer.size.height.0 + 0.5
}

fn area(bounds: Bounds<gpui::ScaledPixels>) -> f32 {
    bounds.size.width.0.max(0.0) * bounds.size.height.0.max(0.0)
}

fn panel_scene(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> PanelScene {
    draw(browser.handle, cx);
    let panel = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("the {selector} is shown"));
    let radius = browser.view(cx, |view| {
        view.chrome_layout()
            .map(|layout| layout.frame.peek.radius)
            .unwrap_or_default()
    });
    browser
        .handle
        .update(cx, |view, window, _| {
            let scale = window.scale_factor();
            let panel = panel.scale(scale);
            let full = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()).scale(scale);
            let scene = window.rendered_scene().flatten_groups();
            let window_raster = scene
                .polychrome_sprites
                .iter()
                .find(|sprite| near(sprite.bounds, full))
                .cloned();
            let fill_order = scene
                .quads
                .iter()
                .filter(|quad| near(quad.bounds, panel) && !quad.background.is_transparent())
                .map(|quad| quad.order)
                .max();
            let opaque_quads = scene
                .quads
                .iter()
                .filter(|quad| {
                    quad.background
                        .as_solid()
                        .is_some_and(|solid| solid.a >= 0.99)
                })
                .map(|quad| (quad.order, quad.bounds))
                .collect();
            PanelScene {
                panel,
                window_frame: full,
                radius,
                scale,
                backdrop: view.backdrop().fallback_backdrop(window),
                image: view.backdrop().fallback_image().cloned(),
                grain: view.backdrop().fallback_grain().map(|(key, _)| key),
                window_raster,
                sprites: scene
                    .polychrome_sprites
                    .iter()
                    .filter(|sprite| inside(panel, sprite.bounds))
                    .cloned()
                    .collect(),
                fill_order,
                opaque_quads,
            }
        })
        .expect("the window is open")
}

fn open_floating_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    let visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_resize(gpui::size(px(1150.0), px(820.0)));
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(point(px(300.), px(400.)), None, gpui::Modifiers::none());
    visual.simulate_mouse_move(point(px(1.), px(400.)), None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(1.0))
        .expect("open");
    browser.redraw(cx);
}

fn grain_sprites<'a>(
    scene: &'a PanelScene,
    over: &gpui::PolychromeSprite,
) -> Vec<&'a gpui::PolychromeSprite> {
    let side = scene.grain.map(|key| key.side as f32).unwrap_or(0.0);
    let whole = |sprite: &gpui::PolychromeSprite| {
        (sprite.bounds.size.width.0 - side).abs() < 0.5
            && (sprite.bounds.size.height.0 - side).abs() < 0.5
    };
    let Some(grain) = scene
        .sprites
        .iter()
        .find(|sprite| whole(sprite))
        .map(|sprite| sprite.tile.tile_id)
    else {
        return Vec::new();
    };
    scene
        .sprites
        .iter()
        .filter(|sprite| sprite.order > over.order && sprite.tile.tile_id == grain)
        .collect()
}

fn sample_image_rgb(image: &gpui::RenderImage, x: i32, y: i32) -> [u8; 3] {
    let dims = image.size(0);
    let width = dims.width.0.max(1);
    let height = dims.height.0.max(1);
    let x = x.clamp(0, width - 1) as usize;
    let y = y.clamp(0, height - 1) as usize;
    let bytes = image.as_bytes(0).expect("raster bytes");
    let offset = (y * width as usize + x) * 4;
    [bytes[offset + 2], bytes[offset + 1], bytes[offset]]
}

#[gpui::test]
fn the_floating_sidebar_paints_the_theme_gradient_and_grain_without_native_materials(
    cx: &mut TestAppContext,
) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open_with(cx, |host| grainy_gradient_space(host, appearance, 0.8));
        open_floating_sidebar(&browser, cx);
        let scene = panel_scene(&browser, cx, "peek-sidebar");
        let backdrop = scene
            .backdrop
            .unwrap_or_else(|| panic!("a {appearance} window without native materials"));
        let raster = scene
            .window_raster
            .expect("the window paints its theme raster");
        let fill = scene
            .fill_order
            .expect("the floating sidebar keeps its solid under-fill");
        let gradient = scene
            .sprites
            .iter()
            .find(|sprite| {
                near(sprite.bounds, scene.panel) && sprite.tile.tile_id == raster.tile.tile_id
            })
            .unwrap_or_else(|| {
                panic!(
                    "the {appearance} floating sidebar paints the window's theme gradient across \
                     itself, not a flat fill: {:?}",
                    scene.sprites.iter().map(|s| s.bounds).collect::<Vec<_>>()
                )
            });
        assert!(gradient.order > fill, "{appearance} gradient over the fill");
        let raster_tile = raster.tile.bounds;
        let panel_tile = gradient.tile.bounds;
        let expected_x = raster_tile.origin.x.0 as f32
            + (scene.panel.origin.x.0 / scene.window_frame.size.width.0)
                * raster_tile.size.width.0 as f32;
        let expected_y = raster_tile.origin.y.0 as f32
            + (scene.panel.origin.y.0 / scene.window_frame.size.height.0)
                * raster_tile.size.height.0 as f32;
        let expected_w = (scene.panel.size.width.0 / scene.window_frame.size.width.0)
            * raster_tile.size.width.0 as f32;
        let expected_h = (scene.panel.size.height.0 / scene.window_frame.size.height.0)
            * raster_tile.size.height.0 as f32;
        assert!(
            (panel_tile.origin.x.0 as f32 - expected_x).abs() <= 2.0
                && (panel_tile.origin.y.0 as f32 - expected_y).abs() <= 2.0
                && (panel_tile.size.width.0 as f32 - expected_w).abs() <= 2.0
                && (panel_tile.size.height.0 as f32 - expected_h).abs() <= 2.0,
            "the {appearance} floating sidebar samples the window gradient at the panel's position \
             ({expected_x:.1}, {expected_y:.1}, {expected_w:.1}x{expected_h:.1}), not {panel_tile:?} \
             of {raster_tile:?}"
        );
        let image = scene
            .image
            .as_ref()
            .expect("the window caches its theme raster image");
        let border = crate::window::backdrop_fallback::RASTER_BORDER as i32;
        let mid_y = border
            + (panel_tile.origin.y.0 - raster_tile.origin.y.0)
            + panel_tile.size.height.0 / 2;
        let panel_left_x = border + (panel_tile.origin.x.0 - raster_tile.origin.x.0);
        let panel_right_x = panel_left_x + panel_tile.size.width.0 - 1;
        let window_right_x = border + raster_tile.size.width.0 - 1;
        let panel_left_rgb = sample_image_rgb(image, panel_left_x, mid_y);
        let panel_right_rgb = sample_image_rgb(image, panel_right_x, mid_y);
        let window_right_rgb = sample_image_rgb(image, window_right_x, mid_y);
        assert!(
            panel_left_rgb[1] > panel_left_rgb[2],
            "the {appearance} panel left edge sits on the green start of the window gradient: {panel_left_rgb:?}"
        );
        assert!(
            window_right_rgb[2] > window_right_rgb[1],
            "the {appearance} window right edge reaches the blue end of the gradient: {window_right_rgb:?}"
        );
        assert!(
            panel_right_rgb[1] > panel_right_rgb[2] && panel_right_rgb[2] < window_right_rgb[2],
            "the {appearance} panel right edge stays in the left portion of the window gradient \
             ({panel_right_rgb:?}) instead of stretching the window's blue right edge ({window_right_rgb:?})"
        );
        let corner = scene.radius * scene.scale;
        for radius in [
            gradient.corner_radii.top_left,
            gradient.corner_radii.top_right,
            gradient.corner_radii.bottom_right,
            gradient.corner_radii.bottom_left,
        ] {
            assert!(
                (radius.0 - corner).abs() < 0.5,
                "the {appearance} gradient follows the panel's {corner} corners, not {radius:?}"
            );
        }
        let key = scene
            .grain
            .unwrap_or_else(|| panic!("a {appearance} grainy window rasterizes its grain"));
        let tiles = grain_sprites(&scene, gradient);
        assert!(
            !tiles.is_empty(),
            "the {appearance} floating sidebar paints the theme's grain"
        );
        let covered: f32 = tiles.iter().map(|tile| area(tile.bounds)).sum();
        assert!(
            (covered - area(scene.panel)).abs() <= area(scene.panel) * 0.01,
            "the {appearance} grain covers the floating sidebar once: {covered} of {}",
            area(scene.panel)
        );
        let opacity = backdrop.grain_opacity();
        for tile in &tiles {
            assert!(
                (tile.opacity - opacity).abs() < 1e-3,
                "the {appearance} grain shows at {opacity}, not {}",
                tile.opacity
            );
            assert!(
                tile.bounds.size.width.0 >= (key.side as f32) / 2.0 - 0.5
                    && tile.bounds.size.height.0 >= (key.side as f32) / 2.0 - 0.5,
                "no {appearance} grain sliver is narrower than half a tile, so the corners stay round: {:?}",
                tile.bounds
            );
        }
        let rounded = tiles
            .iter()
            .filter(|tile| {
                [
                    tile.corner_radii.top_left,
                    tile.corner_radii.top_right,
                    tile.corner_radii.bottom_right,
                    tile.corner_radii.bottom_left,
                ]
                .iter()
                .any(|radius| (radius.0 - corner).abs() < 0.5)
            })
            .count();
        assert!(
            rounded >= 1,
            "the {appearance} grain is clipped to the panel's rounded corners"
        );
    }
}

#[gpui::test]
fn the_floating_sidebar_scales_its_fallback_corner_radius_with_interface_scale(
    cx: &mut TestAppContext,
) {
    struct ResetScale(f32);
    impl Drop for ResetScale {
        fn drop(&mut self) {
            crate::scale::set(self.0);
        }
    }
    let _reset = ResetScale(crate::scale::current());
    let browser = Browser::open_with(cx, |host| {
        grainy_gradient_space(host, "dark", 0.8);
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("interfaceScale", 1.5),
            from_sync: false,
        });
    });
    open_floating_sidebar(&browser, cx);
    let scene = panel_scene(&browser, cx, "peek-sidebar");
    let raster = scene
        .window_raster
        .expect("the window paints its theme raster");
    let gradient = scene
        .sprites
        .iter()
        .find(|sprite| {
            near(sprite.bounds, scene.panel) && sprite.tile.tile_id == raster.tile.tile_id
        })
        .expect("the floating sidebar paints the scaled theme gradient");
    let expected = scene.radius * 1.5 * scene.scale;
    for radius in [
        gradient.corner_radii.top_left,
        gradient.corner_radii.top_right,
        gradient.corner_radii.bottom_right,
        gradient.corner_radii.bottom_left,
    ] {
        assert!(
            (radius.0 - expected).abs() < 0.5,
            "the scaled fallback corner radius should be {expected}, not {radius:?}"
        );
    }
}

#[gpui::test]
fn the_floating_sidebar_leaves_the_theme_to_native_materials(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| grainy_green_space(host, "dark", 0.8));
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_visual_effects(true);
    open_floating_sidebar(&browser, cx);
    let scene = panel_scene(&browser, cx, "peek-sidebar");
    assert!(scene.backdrop.is_none());
    assert!(
        scene
            .sprites
            .iter()
            .all(|sprite| !near(sprite.bounds, scene.panel)),
        "the floating sidebar paints no raster over its native material"
    );
    assert!(scene.grain.is_none());
}

#[gpui::test]
fn the_docked_sidebar_shows_the_window_grain_without_native_materials(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open_with(cx, |host| grainy_green_space(host, appearance, 0.8));
        let scene = panel_scene(&browser, cx, "sidebar");
        assert!(scene.backdrop.is_some(), "{appearance}");
        let key = scene
            .grain
            .unwrap_or_else(|| panic!("a {appearance} grainy window rasterizes its grain"));
        let side = key.side as f32;
        let tiles: Vec<_> = scene
            .sprites
            .iter()
            .filter(|sprite| {
                (sprite.bounds.size.width.0 - side).abs() < 0.5
                    && (sprite.bounds.size.height.0 - side).abs() < 0.5
            })
            .collect();
        assert!(
            !tiles.is_empty(),
            "the {appearance} docked sidebar sits over the window's grain"
        );
        let grain_order = tiles.iter().map(|tile| tile.order).max().expect("tiles");
        let hidden = scene
            .opaque_quads
            .iter()
            .filter(|(order, bounds)| {
                *order > grain_order
                    && area(bounds.intersect(&scene.panel)) > area(scene.panel) / 4.0
            })
            .collect::<Vec<_>>();
        assert!(
            hidden.is_empty(),
            "nothing opaque covers the {appearance} docked sidebar's grain: {hidden:?}"
        );
    }
}

fn show_hover_card(browser: &Browser, cx: &mut TestAppContext) {
    let tab = browser.new_tab(cx, "https://example.org/");
    let row = super::support::tab_row(browser, cx, &tab);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(
            ardia_theme::motion::HOVER_CARD_DELAY_MS
                + ardia_theme::motion::HOVER_CARD_FADE_MS
                + 100,
        ));
    visual.run_until_parked();
}

fn card_paints_the_window_raster(scene: &PanelScene) -> Option<u32> {
    let raster = scene.window_raster.as_ref()?;
    scene
        .sprites
        .iter()
        .any(|sprite| {
            near(sprite.bounds, scene.panel) && sprite.tile.tile_id == raster.tile.tile_id
        })
        .then_some(raster.tile.tile_id.0)
}

#[gpui::test]
fn the_tab_hover_card_paints_the_theme_gradient_without_native_materials(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = Browser::open_with(cx, |host| grainy_gradient_space(host, appearance, 0.0));
        show_hover_card(&browser, cx);
        let scene = panel_scene(&browser, cx, "hover-card-backdrop");
        assert!(
            card_paints_the_window_raster(&scene).is_some(),
            "the {appearance} hover card paints the window's theme gradient behind the sidebar ink, \
             not a flat fill: {:?}",
            scene.sprites.iter().map(|s| s.bounds).collect::<Vec<_>>()
        );
    }
}

#[gpui::test]
fn the_tab_hover_card_repaints_a_new_theme_on_the_same_frame_as_the_window(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| grainy_gradient_space(host, "dark", 0.0));
    show_hover_card(&browser, cx);
    let before = panel_scene(&browser, cx, "hover-card-backdrop");
    assert!(
        card_paints_the_window_raster(&before).is_some(),
        "the card wears the theme"
    );
    let shown = |browser: &Browser, cx: &mut TestAppContext| {
        browser.view(cx, |view| view.backdrop().fallback_image().cloned())
    };
    let old = shown(&browser, cx).expect("the window paints its theme raster");
    grainy_space(&browser.host, "light", 0.0, BLUE, GREEN);
    cx.run_until_parked();
    let new = shown(&browser, cx).expect("the window paints its new theme raster");
    assert!(
        !Arc::ptr_eq(&old, &new),
        "the window rebuilds its raster on the first frame after the theme changes"
    );
    let handed = crate::sidebar::hover_card::painted_backdrop(browser.window.as_str())
        .expect("the hover card is handed the window's raster");
    assert!(
        Arc::ptr_eq(&handed.image, &new),
        "on that same frame the hover card wears the raster the window paints, not the old one"
    );
}
