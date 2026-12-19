use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ardia_state::actions::Topics;
use ardia_theme::RgbaColor;
use ardia_theme::winter_icon::WinterIconThemeKey;

use crate::app_icon_choice::{
    DEV_BUNDLE_ICON, clear_default_preview, platform_bundle_icon_name, platform_icon_theme,
    restyles_icons, show_default,
};
use crate::coordinator::AppCoordinator;

#[cfg(not(test))]
static ACTIVE_THEME: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    static ACTIVE_THEME: AtomicU64 = const { AtomicU64::new(0) };
}

#[cfg(not(test))]
fn with_active_theme<R>(use_slot: impl FnOnce(&AtomicU64) -> R) -> R {
    use_slot(&ACTIVE_THEME)
}

#[cfg(test)]
fn with_active_theme<R>(use_slot: impl FnOnce(&AtomicU64) -> R) -> R {
    ACTIVE_THEME.with(use_slot)
}

#[cfg(not(test))]
static DOCK_ICON_RESTORED: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    static DOCK_ICON_RESTORED: AtomicBool = const { AtomicBool::new(false) };
}

#[cfg(not(test))]
fn with_dock_icon_restored<R>(use_flag: impl FnOnce(&AtomicBool) -> R) -> R {
    use_flag(&DOCK_ICON_RESTORED)
}

#[cfg(test)]
fn with_dock_icon_restored<R>(use_flag: impl FnOnce(&AtomicBool) -> R) -> R {
    DOCK_ICON_RESTORED.with(use_flag)
}

fn dock_icon_restored() -> bool {
    with_dock_icon_restored(|restored| restored.load(Ordering::Acquire))
}

const THEME_PRESENT_BIT: u64 = 1 << 32;

fn pack_theme(key: Option<WinterIconThemeKey>) -> u64 {
    match key {
        Some(key) => {
            THEME_PRESENT_BIT
                | (u64::from(key.r) << 24)
                | (u64::from(key.g) << 16)
                | (u64::from(key.b) << 8)
                | u64::from(key.dark)
        }
        None => 0,
    }
}

fn unpack_theme(bits: u64) -> Option<WinterIconThemeKey> {
    if bits & THEME_PRESENT_BIT == 0 {
        return None;
    }
    Some(WinterIconThemeKey {
        r: ((bits >> 24) & 0xFF) as u8,
        g: ((bits >> 16) & 0xFF) as u8,
        b: ((bits >> 8) & 0xFF) as u8,
        dark: (bits & 1) != 0,
    })
}

pub(crate) fn shrink_premultiplied(image: &image::RgbaImage, pixels: u32) -> image::RgbaImage {
    if image.width() == pixels && image.height() == pixels {
        return image.clone();
    }
    let mut premultiplied = image.clone();
    for pixel in premultiplied.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let mut shrunk = image::imageops::resize(
        &premultiplied,
        pixels,
        pixels,
        image::imageops::FilterType::Triangle,
    );
    for pixel in shrunk.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 {
            pixel.0 = [0; 4];
            continue;
        }
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    shrunk
}

pub(crate) fn downscale_png(bytes: &[u8], pixels: u32) -> Option<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::{ColorType, ImageEncoder};

    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let resized = shrink_premultiplied(&decoded.to_rgba8(), pixels);
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(resized.as_raw(), pixels, pixels, ColorType::Rgba8.into())
        .ok()?;
    Some(out)
}

pub(crate) fn active_theme_bits() -> u64 {
    with_active_theme(|slot| slot.load(Ordering::Acquire))
}

pub(crate) fn theme_override_for(
    saved: &'static str,
    theme: Option<&str>,
    bundle_icon: Option<&str>,
    active_theme: Option<WinterIconThemeKey>,
) -> Option<WinterIconThemeKey> {
    if saved != "default" || bundle_icon == Some(DEV_BUNDLE_ICON) || restyles_icons(theme) {
        None
    } else {
        active_theme
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn active_theme_override() -> Option<WinterIconThemeKey> {
    theme_override_for(
        crate::app_icon_choice::current(),
        platform_icon_theme().as_deref(),
        platform_bundle_icon_name().as_deref(),
        unpack_theme(active_theme_bits()),
    )
}

pub(crate) fn theme_preview_png(theme_bits: u64, side: u32) -> Option<Vec<u8>> {
    let key = theme_override_for(
        "default",
        platform_icon_theme().as_deref(),
        platform_bundle_icon_name().as_deref(),
        unpack_theme(theme_bits),
    )?;
    themed_icon_png(key, side)
}

pub(crate) fn themed_icon_png(key: WinterIconThemeKey, size: u32) -> Option<Vec<u8>> {
    ardia_ui::winter_icon::rasterize_themed_mac_icon_png(key.accent(), key.dark, size)
}

pub(crate) fn sync_theme(seed: Option<(RgbaColor, bool)>) -> bool {
    let next = pack_theme(seed.map(|(color, dark)| WinterIconThemeKey::from_rgba(color, dark)));
    if with_active_theme(|slot| slot.swap(next, Ordering::AcqRel)) == next {
        return false;
    }
    clear_default_preview();
    show_default();
    true
}

impl AppCoordinator {
    fn app_icon_theme_seed(&self) -> Option<(RgbaColor, bool)> {
        let state = self.store.snapshot();
        if !state.settings.app_icon_tint_with_theme {
            return None;
        }
        let system_dark = self.system_dark();
        let profile_id = self
            .command_window(&state)
            .and_then(|id| state.window(id.as_str()))
            .filter(|window| window.kind != ardia_state::windows::WindowKind::Incognito)
            .map(|window| window.profile_id.clone())
            .unwrap_or_else(|| state.last_active_profile());
        let profile = state.profiles.get(&profile_id)?;
        let look = profile.look();
        let dark = state
            .profile_theme(&profile_id, false, system_dark, false)
            .dark();
        ardia_theme::winter_icon::theme_seed(&look, dark)
    }

    pub(crate) fn app_icon_choices(&self) -> Vec<ardia_ui::AppIconChoice> {
        let me = self.weak();
        crate::app_icon_choice::choices(move || {
            if let Some(me) = me.upgrade() {
                me.signal.emit(ardia_ui::host_data::HostTopics::APP_ICONS);
            }
        })
    }

    pub(crate) fn sync_app_icon_theme(&self) {
        if sync_theme(self.app_icon_theme_seed()) {
            self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
        }
    }

    pub(crate) fn restore_app_icon(&self) {
        crate::app_icon_choice::restore();
        with_dock_icon_restored(|restored| restored.store(true, Ordering::Release));
        self.sync_app_icon_theme();
    }

    pub(crate) fn sync_app_icon_on_stale(&self, on_owner: bool) {
        if self.is_started() && dock_icon_restored() {
            if on_owner {
                self.sync_app_icon_theme();
            } else {
                self.app_icon_stale.store(true, Ordering::Release);
                self.wake();
            }
        }
    }

    pub(crate) fn sync_app_icon_on_update(&self, topics: Topics) {
        if self.is_started()
            && dock_icon_restored()
            && topics
                .intersects(Topics::PROFILES | Topics::SETTINGS | Topics::FOCUS | Topics::WINDOWS)
        {
            self.app_icon_stale.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_icon_choice::{VARIANTS, render_preview};

    fn preview(id: &str) -> Option<std::sync::Arc<gpui::Image>> {
        let variant = VARIANTS.iter().find(|variant| variant.id == id)?;
        Some(render_preview(variant, active_theme_bits()))
    }

    const NATIVE_BUNDLE_ICON_1024: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/resources/AppIcon.appiconset/icon_512x512_2x.png"
    ));

    const SILHOUETTE_ALPHA: u8 = 128;

    const TANGENT_ROWS: u32 = 4;

    const CORNER_CURVE_TOLERANCE_PX: f64 = 2.5;

    struct Silhouette {
        left: u32,
        top: u32,
        right: u32,
        bottom: u32,
        diagonal_inset: [u32; 4],
        corner_rows: Vec<f64>,
    }

    fn decode_png(bytes: &[u8]) -> image::RgbaImage {
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .expect("png decodes")
            .to_rgba8()
    }

    fn silhouette(image: &image::RgbaImage) -> Silhouette {
        let solid = |x: u32, y: u32| image.get_pixel(x, y)[3] >= SILHOUETTE_ALPHA;
        let (width, height) = image.dimensions();
        let rows: Vec<u32> = (0..height)
            .filter(|&y| (0..width).any(|x| solid(x, y)))
            .collect();
        let cols: Vec<u32> = (0..width)
            .filter(|&x| (0..height).any(|y| solid(x, y)))
            .collect();
        let (left, right) = (cols[0], *cols.last().unwrap());
        let (top, bottom) = (rows[0], *rows.last().unwrap());
        let diagonal = |dx: i64, dy: i64| -> u32 {
            let start_x = if dx > 0 { left } else { right } as i64;
            let start_y = if dy > 0 { top } else { bottom } as i64;
            (0..)
                .find(|&step: &i64| {
                    solid((start_x + dx * step) as u32, (start_y + dy * step) as u32)
                })
                .unwrap() as u32
        };
        let side = right - left + 1;
        let corner_rows = (top + TANGENT_ROWS..top + side * 2 / 5)
            .map(|y| {
                let alpha = |x: u32| f64::from(image.get_pixel(x, y)[3]);
                let edge = (left..left + side / 2)
                    .find(|&x| solid(x, y))
                    .unwrap_or(left + side / 2);
                let (before, after) = (alpha(edge.saturating_sub(1)), alpha(edge));
                let crossing = (f64::from(SILHOUETTE_ALPHA) - before) / (after - before).max(1.0);
                f64::from(edge) - 1.0 - f64::from(left) + crossing
            })
            .collect();
        Silhouette {
            left,
            top,
            right: width - 1 - right,
            bottom: height - 1 - bottom,
            diagonal_inset: [
                diagonal(1, 1),
                diagonal(-1, 1),
                diagonal(-1, -1),
                diagonal(1, -1),
            ],
            corner_rows,
        }
    }

    #[test]
    fn themed_dock_icon_matches_native_bundle_icon_silhouette() {
        let native = silhouette(&decode_png(NATIVE_BUNDLE_ICON_1024));
        assert_eq!(
            (native.left, native.top, native.right, native.bottom),
            (100, 100, 100, 100)
        );
        for (color, dark) in [
            (ardia_theme::ProfileColor::Green.spec().swatch, false),
            (ardia_theme::ProfileColor::Plum.spec().swatch, true),
            (ardia_theme::ProfileColor::Blue.spec().swatch, false),
        ] {
            let png = ardia_ui::winter_icon::rasterize_themed_mac_icon_png(color, dark, 1024)
                .expect("themed dock icon renders");
            let themed = silhouette(&decode_png(&png));
            assert_eq!(
                (themed.left, themed.top, themed.right, themed.bottom),
                (native.left, native.top, native.right, native.bottom),
                "themed icon inset must match the native bundle icon grid"
            );
            for (corner, (themed_inset, native_inset)) in themed
                .diagonal_inset
                .iter()
                .zip(native.diagonal_inset.iter())
                .enumerate()
            {
                assert!(
                    themed_inset.abs_diff(*native_inset) <= 1,
                    "corner {corner} 45° inset {themed_inset}px differs from native {native_inset}px"
                );
            }
            let worst = themed
                .corner_rows
                .iter()
                .zip(native.corner_rows.iter())
                .map(|(themed_edge, native_edge)| (themed_edge - native_edge).abs())
                .fold(0.0_f64, f64::max);
            assert!(
                worst <= CORNER_CURVE_TOLERANCE_PX,
                "themed corner curve strays {worst:.2}px from the native bundle icon"
            );
        }
    }

    fn started_coordinator() -> std::sync::Arc<AppCoordinator> {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("icontint"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        app
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    fn act(app: &AppCoordinator, action: ardia_state::Action) {
        app.dispatch_action(action).expect("action applies");
        settle(app);
    }

    fn set_tint(app: &AppCoordinator, on: bool) {
        act(
            app,
            ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("appIconTintWithTheme", on),
                from_sync: false,
            },
        );
    }

    fn shown_hue() -> Option<(u8, u8, u8)> {
        unpack_theme(active_theme_bits()).map(|key| (key.r, key.g, key.b))
    }

    fn hue_of(color: ardia_theme::ProfileColor) -> Option<(u8, u8, u8)> {
        let key = WinterIconThemeKey::from_rgba(color.spec().swatch, false);
        Some((key.r, key.g, key.b))
    }

    #[test]
    fn the_tint_setting_defaults_on_stays_on_this_mac_and_survives_a_reload() {
        use ardia_state::settings::Settings;

        assert!(Settings::default().app_icon_tint_with_theme);
        assert!(
            !Settings::info("appIconTintWithTheme")
                .expect("a setting")
                .synced
        );
        let mut settings = Settings::default();
        settings
            .set("appIconTintWithTheme", &serde_json::json!(false))
            .expect("a boolean is accepted");
        assert!(
            settings
                .set("appIconTintWithTheme", &serde_json::json!("off"))
                .is_err()
        );
        let saved = serde_json::to_value(&settings).expect("settings serialize");
        assert_eq!(saved["appIconTintWithTheme"], serde_json::json!(false));
        assert!(!Settings::from_value(Some(&saved)).app_icon_tint_with_theme);
    }

    #[test]
    fn turning_the_tint_off_keeps_the_winter_icon_neutral_across_profile_switches() {
        use ardia_theme::ProfileColor;

        sync_theme(None);
        let app = started_coordinator();
        act(
            &app,
            ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
        );
        let window = app
            .command_window(&app.store().snapshot())
            .expect("the window Ardia acts on");
        for (id, color) in [("work", ProfileColor::Green), ("play", ProfileColor::Plum)] {
            act(
                &app,
                ardia_state::Action::CreateProfileAs {
                    id: ardia_state::ProfileId::new(id),
                    name: id.into(),
                    color: Some(color),
                    icon: None,
                },
            );
        }
        let switch_to = |id: &str| {
            act(
                &app,
                ardia_state::Action::SwitchProfile {
                    window: window.clone(),
                    profile: ardia_state::ProfileId::new(id),
                },
            );
        };

        switch_to("work");
        assert_eq!(shown_hue(), hue_of(ProfileColor::Green));

        set_tint(&app, false);
        assert_eq!(
            shown_hue(),
            None,
            "turning it off shows the neutral icon at once"
        );

        switch_to("play");
        assert_eq!(shown_hue(), None, "a profile switch leaves it neutral");
        switch_to("work");
        assert_eq!(shown_hue(), None);

        set_tint(&app, true);
        assert_eq!(
            shown_hue(),
            hue_of(ProfileColor::Green),
            "turning it back on tints it with the active profile at once"
        );
        switch_to("play");
        assert_eq!(shown_hue(), hue_of(ProfileColor::Plum));
    }

    #[test]
    fn the_first_window_opens_before_the_themed_dock_icon_is_drawn() {
        use ardia_theme::ProfileColor;

        sync_theme(None);
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("icondefer"),
        ));
        let profile = store.snapshot().last_active_profile();
        store
            .dispatch(ardia_state::Action::UpdateProfile {
                profile,
                patch: ardia_state::actions::ProfilePatch {
                    color: Some(ProfileColor::Green),
                    ..ardia_state::actions::ProfilePatch::default()
                },
            })
            .expect("the profile takes a color");
        store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://restored.example/".into()),
                frame: None,
            })
            .expect("a restored window");
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.show_windows_before_tabs();
        app.start();
        app.theme_stale();
        assert_eq!(
            shown_hue(),
            None,
            "opening the first window leaves the Dock icon for after the windows are up"
        );
        settle(&app);
        assert_eq!(
            shown_hue(),
            hue_of(ProfileColor::Green),
            "the launch restore tints the Dock icon once the first windows are up"
        );
        app.theme_stale();
        assert_eq!(shown_hue(), hue_of(ProfileColor::Green));
    }

    #[test]
    fn theme_override_activates_only_for_regular_default_icon_and_updates_preview() {
        let green = ardia_theme::ProfileColor::Green.spec().swatch;
        let plum = ardia_theme::ProfileColor::Plum.spec().swatch;
        let key = WinterIconThemeKey::from_rgba(green, false);

        assert_eq!(
            theme_override_for("default", None, None, Some(key)),
            Some(key)
        );
        assert_eq!(
            theme_override_for("default", Some("RegularDark"), None, Some(key)),
            Some(key)
        );
        assert_eq!(theme_override_for("midnight", None, None, Some(key)), None);
        assert_eq!(
            theme_override_for("default", Some("TintedDark"), None, Some(key)),
            None
        );
        assert_eq!(
            theme_override_for("default", Some("ClearLight"), None, Some(key)),
            None
        );
        assert_eq!(
            theme_override_for("default", None, Some(DEV_BUNDLE_ICON), Some(key)),
            None
        );
        assert_eq!(theme_override_for("default", None, None, None), None);

        sync_theme(None);
        let uncustomized = preview("default").expect("default preview");
        sync_theme(Some((green, false)));
        let themed_green = preview("default").expect("green default preview");
        sync_theme(Some((plum, true)));
        let themed_plum_dark = preview("default").expect("plum dark default preview");

        assert_ne!(uncustomized.bytes, themed_green.bytes);
        assert_ne!(themed_green.bytes, themed_plum_dark.bytes);
        if crate::app_icon_choice::current() == "default"
            && !restyles_icons(platform_icon_theme().as_deref())
            && platform_bundle_icon_name().as_deref() != Some(DEV_BUNDLE_ICON)
        {
            let key = active_theme_override();
            assert_eq!(key, Some(WinterIconThemeKey::from_rgba(plum, true)));
            let dock_png = key
                .and_then(|key| themed_icon_png(key, 128))
                .expect("dock override png");
            assert!(dock_png.starts_with(b"\x89PNG"));
        }
    }
}
