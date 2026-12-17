#[cfg(not(target_os = "macos"))]
mod desktop;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "windows", all(test, not(target_os = "macos"))))]
mod taskbar;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(target_os = "macos"))]
use desktop as platform;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(all(test, not(target_os = "macos")))]
pub use desktop::loaded_by;
#[cfg(not(target_os = "macos"))]
pub use desktop::{apply_to_windows, load};
pub use platform::{current, note, saved_by};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::app_icon_theme::{
    active_theme_bits, active_theme_preview_png, downscale_png, shrink_premultiplied,
};

pub const DEFAULTS_KEY: &str = "ACAppIcon";

pub const PREVIEW_PIXELS: isize = 112;

pub struct Variant {
    pub id: &'static str,
    pub name: &'static str,
    pub flat: bool,
    pub artwork: Option<&'static [u8]>,
}

macro_rules! art {
    ($name:literal) => {
        Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/resources/app-icons/",
            $name,
            ".png"
        )) as &'static [u8])
    };
}

pub const DEFAULT_ARTWORK: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/resources/AppIcon.appiconset/icon_128x128_2x.png"
));

pub static VARIANTS: [Variant; 14] = [
    Variant {
        id: "default",
        name: "Default",
        flat: false,
        artwork: None,
    },
    Variant {
        id: "midnight",
        name: "Midnight",
        flat: false,
        artwork: art!("midnight"),
    },
    Variant {
        id: "daylight",
        name: "Daylight",
        flat: false,
        artwork: art!("daylight"),
    },
    Variant {
        id: "plum",
        name: "Plum",
        flat: false,
        artwork: art!("plum"),
    },
    Variant {
        id: "ocean",
        name: "Ocean",
        flat: false,
        artwork: art!("ocean"),
    },
    Variant {
        id: "mono",
        name: "Mono",
        flat: false,
        artwork: art!("mono"),
    },
    Variant {
        id: "noir",
        name: "Noir",
        flat: false,
        artwork: art!("noir"),
    },
    Variant {
        id: "default-flat",
        name: "Default",
        flat: true,
        artwork: art!("default-flat"),
    },
    Variant {
        id: "midnight-flat",
        name: "Midnight",
        flat: true,
        artwork: art!("midnight-flat"),
    },
    Variant {
        id: "daylight-flat",
        name: "Daylight",
        flat: true,
        artwork: art!("daylight-flat"),
    },
    Variant {
        id: "plum-flat",
        name: "Plum",
        flat: true,
        artwork: art!("plum-flat"),
    },
    Variant {
        id: "ocean-flat",
        name: "Ocean",
        flat: true,
        artwork: art!("ocean-flat"),
    },
    Variant {
        id: "mono-flat",
        name: "Mono",
        flat: true,
        artwork: art!("mono-flat"),
    },
    Variant {
        id: "noir-flat",
        name: "Noir",
        flat: true,
        artwork: art!("noir-flat"),
    },
];

pub(crate) fn choices() -> Vec<ardia_ui::AppIconChoice> {
    VARIANTS
        .iter()
        .map(|variant| ardia_ui::AppIconChoice {
            id: variant.id.to_owned(),
            name: variant.name.to_owned(),
            flat: variant.flat,
            preview: preview(variant.id),
        })
        .collect()
}

pub fn checked(saved: Option<&str>) -> &'static str {
    saved
        .and_then(|id| VARIANTS.iter().find(|variant| variant.id == id))
        .map_or("default", |variant| variant.id)
}

type PreviewKey = (&'static str, u64);

fn previews() -> &'static Mutex<HashMap<PreviewKey, Arc<gpui::Image>>> {
    static PREVIEWS: OnceLock<Mutex<HashMap<PreviewKey, Arc<gpui::Image>>>> = OnceLock::new();
    PREVIEWS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn clear_default_preview() {
    if let Ok(mut cache) = previews().lock() {
        cache.retain(|(id, _), _| *id != "default");
    }
}

pub(crate) fn platform_icon_theme() -> Option<String> {
    platform::icon_theme()
}

pub(crate) fn platform_bundle_icon_name() -> Option<String> {
    platform::bundle_icon_name()
}

pub(crate) fn show_default() {
    if shown() == "default" {
        platform::show("default");
    }
}

pub const TASKBAR_ICON_SIDES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

pub fn taskbar_ico(id: &str) -> Option<Vec<u8>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};

    let artwork = VARIANTS.iter().find(|variant| variant.id == id)?.artwork?;
    let source = image::load_from_memory_with_format(artwork, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let frames = TASKBAR_ICON_SIDES
        .iter()
        .map(|side| {
            let frame = shrink_premultiplied(&source, *side);
            IcoFrame::as_png(frame.as_raw(), *side, *side, image::ColorType::Rgba8.into())
        })
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&frames).ok()?;
    Some(out)
}

pub fn preview(id: &str) -> Option<Arc<gpui::Image>> {
    let variant = VARIANTS.iter().find(|variant| variant.id == id)?;
    let key = (
        variant.id,
        variant.artwork.map_or_else(active_theme_bits, |_| 0),
    );
    if let Ok(cache) = previews().lock()
        && let Some(found) = cache.get(&key)
    {
        return Some(Arc::clone(found));
    }
    let side = PREVIEW_PIXELS as u32;
    let bytes = match variant.artwork {
        Some(bytes) => downscale_png(bytes, side).unwrap_or_else(|| bytes.to_vec()),
        None => active_theme_preview_png(side)
            .or_else(platform::bundle_icon_png)
            .or_else(|| downscale_png(DEFAULT_ARTWORK, side))
            .unwrap_or_else(|| DEFAULT_ARTWORK.to_vec()),
    };
    let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes));
    if let Ok(mut cache) = previews().lock() {
        let entry = cache.entry(key).or_insert_with(|| Arc::clone(&image));
        return Some(Arc::clone(entry));
    }
    Some(image)
}

static PREVIEWS_WARMING: AtomicBool = AtomicBool::new(false);

pub fn warm_previews() {
    if PREVIEWS_WARMING.swap(true, Ordering::AcqRel) {
        return;
    }
    let carried = crate::counted::carried();
    let _ = std::thread::Builder::new()
        .name("ardia-icon-previews".into())
        .spawn(move || {
            let _counting = carried.enter();
            for variant in VARIANTS.iter().skip(1) {
                let _ = preview(variant.id);
            }
        });
}

pub const DEV_BUNDLE_ICON: &str = "AppIcon-Dev";

pub fn restyles_icons(theme: Option<&str>) -> bool {
    theme.is_some_and(|theme| theme.starts_with("Tinted") || theme.starts_with("Clear"))
}

pub fn shown_for(
    saved: &'static str,
    theme: Option<&str>,
    bundle_icon: Option<&str>,
) -> &'static str {
    if bundle_icon == Some(DEV_BUNDLE_ICON) || restyles_icons(theme) {
        "default"
    } else {
        saved
    }
}

const UNSET_SLOT: u32 = u32::MAX;
static CURRENT_STATE: AtomicU64 = AtomicU64::new(UNSET_SLOT as u64);

fn pack_current(epoch: u32, slot: u32) -> u64 {
    ((epoch as u64) << 32) | (slot as u64)
}

fn unpack_current(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, packed as u32)
}

fn index_of(id: &str) -> Option<usize> {
    VARIANTS.iter().position(|variant| variant.id == id)
}

fn invalidate_state(state: &AtomicU64) {
    let mut cur = state.load(Ordering::Acquire);
    loop {
        let (epoch, _) = unpack_current(cur);
        let next = pack_current(epoch.wrapping_add(1), UNSET_SLOT);
        match state.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(observed) => cur = observed,
        }
    }
}

fn try_publish_state(state: &AtomicU64, epoch: u32, idx: u32) -> bool {
    state
        .compare_exchange(
            pack_current(epoch, UNSET_SLOT),
            pack_current(epoch, idx),
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
}

pub(crate) fn invalidate_current_cache() {
    invalidate_state(&CURRENT_STATE);
}

fn load_current_index() -> usize {
    loop {
        let observed = CURRENT_STATE.load(Ordering::Acquire);
        let (epoch, slot) = unpack_current(observed);
        if (slot as usize) < VARIANTS.len() {
            return slot as usize;
        }
        let id = checked(platform::saved().as_deref());
        let idx = index_of(id).unwrap_or(0) as u32;
        if try_publish_state(&CURRENT_STATE, epoch, idx) {
            return idx as usize;
        }
    }
}

pub fn shown() -> &'static str {
    shown_for(
        current(),
        platform::icon_theme().as_deref(),
        platform::bundle_icon_name().as_deref(),
    )
}

pub fn set(id: &str, apply: bool) {
    let Some(idx) = index_of(id) else {
        return;
    };
    let canonical = VARIANTS[idx].id;
    if !platform::save(canonical) {
        return;
    }
    invalidate_current_cache();
    let _ = load_current_index();
    if apply {
        platform::apply(shown(), Some(canonical));
    }
    platform::announce(canonical);
}

static SCRATCH_INSTANCE: AtomicBool = AtomicBool::new(false);
static REGISTERS_WITH_LAUNCH_SERVICES: AtomicBool = AtomicBool::new(false);

pub fn note_instance(scratch: bool) {
    SCRATCH_INSTANCE.store(scratch, Ordering::Relaxed);
}

fn changes_the_bundle() -> bool {
    crate::bundle_icon::bundle_changes_allowed(SCRATCH_INSTANCE.load(Ordering::Relaxed))
}

pub fn restore() {
    REGISTERS_WITH_LAUNCH_SERVICES.store(changes_the_bundle(), Ordering::Relaxed);
    if !platform::claim_dock_tile() {
        ardia_telemetry::counts::count("dock_tile_claim_misses");
    }
    platform::note_launch();
    platform::watch_icon_style();
    invalidate_current_cache();
    let _ = load_current_index();
    platform::apply(shown(), None);
}

pub fn restyle() {
    ardia_telemetry::counts::count("app_icon_restyles");
    clear_default_preview();
    platform::apply(shown(), None);
}

pub fn reappear() {
    platform::show(shown());
}

pub fn on_bundle() -> Option<&'static str> {
    platform::on_bundle(shown())
}

pub fn reclaim_dock_tile() {
    if platform::clear_engine_dock_tile_view() {
        ardia_telemetry::counts::count("dock_tile_reclaims");
        platform::show(shown());
    }
}

#[cfg(test)]
mod tests;
