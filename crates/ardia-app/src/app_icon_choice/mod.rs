pub use platform::api::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::app_icon_theme::{
    active_theme_bits, downscale_png, shrink_premultiplied, theme_preview_png,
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

pub(crate) fn choices(ready: impl FnOnce() + Send + 'static) -> Vec<ardia_ui::AppIconChoice> {
    PREVIEWS.choices(Box::new(ready))
}

pub fn checked(saved: Option<&str>) -> &'static str {
    saved
        .and_then(|id| VARIANTS.iter().find(|variant| variant.id == id))
        .map_or("default", |variant| variant.id)
}

type PreviewKey = (&'static str, u64);
type Ready = Box<dyn FnOnce() + Send>;
type Render = fn(&Variant, u64) -> Arc<gpui::Image>;

struct PreviewQueue {
    wanted: Vec<(&'static Variant, u64)>,
    ready: Vec<Ready>,
    running: bool,
}

struct PreviewImages {
    by_key: BTreeMap<PreviewKey, Arc<gpui::Image>>,
    default_epoch: u64,
}

struct Previews {
    images: Mutex<PreviewImages>,
    queue: Mutex<PreviewQueue>,
    render: Render,
}

static PREVIEWS: Previews = Previews::new(render_preview);

fn key_of(variant: &'static Variant) -> PreviewKey {
    (
        variant.id,
        variant.artwork.map_or_else(active_theme_bits, |_| 0),
    )
}

impl Previews {
    const fn new(render: Render) -> Self {
        Previews {
            images: Mutex::new(PreviewImages {
                by_key: BTreeMap::new(),
                default_epoch: 0,
            }),
            queue: Mutex::new(PreviewQueue {
                wanted: Vec::new(),
                ready: Vec::new(),
                running: false,
            }),
            render,
        }
    }

    fn cached(&self, key: PreviewKey) -> Option<Arc<gpui::Image>> {
        self.images.lock().ok()?.by_key.get(&key).cloned()
    }

    fn default_epoch(&self) -> Option<u64> {
        Some(self.images.lock().ok()?.default_epoch)
    }

    fn store(&self, key: PreviewKey, epoch: u64, image: Arc<gpui::Image>) -> bool {
        let Ok(mut images) = self.images.lock() else {
            return false;
        };
        if key.0 == "default" && images.default_epoch != epoch {
            return false;
        }
        images.by_key.entry(key).or_insert(image);
        true
    }

    fn choices(&'static self, ready: Ready) -> Vec<ardia_ui::AppIconChoice> {
        let mut missing = Vec::new();
        let choices = VARIANTS
            .iter()
            .map(|variant| {
                let key = key_of(variant);
                let preview = self.cached(key);
                if preview.is_none() {
                    missing.push((variant, key.1));
                }
                ardia_ui::AppIconChoice {
                    id: variant.id.to_owned(),
                    name: variant.name.to_owned(),
                    flat: variant.flat,
                    preview,
                }
            })
            .collect();
        if !missing.is_empty() {
            self.warm(missing, Some(ready));
        }
        choices
    }

    fn clear_default(&self) {
        if let Ok(mut images) = self.images.lock() {
            images.default_epoch = images.default_epoch.wrapping_add(1);
            images.by_key.retain(|(id, _), _| *id != "default");
        }
    }

    fn warm(&'static self, wanted: Vec<(&'static Variant, u64)>, ready: Option<Ready>) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        queue.wanted.extend(wanted);
        queue.ready.extend(ready);
        if std::mem::replace(&mut queue.running, true) {
            return;
        }
        drop(queue);
        let carried = crate::counted::carried();
        let started = std::thread::Builder::new()
            .name("ardia-icon-previews".into())
            .spawn(move || {
                let _counting = carried.enter();
                ardia_platform::scheduling::ThreadRole::Utility.apply();
                self.fill();
            });
        if started.is_err()
            && let Ok(mut queue) = self.queue.lock()
        {
            queue.running = false;
        }
    }

    fn fill(&self) {
        loop {
            let Ok(mut queue) = self.queue.lock() else {
                return;
            };
            if queue.wanted.is_empty() {
                queue.running = false;
                let ready = std::mem::take(&mut queue.ready);
                drop(queue);
                ready.into_iter().for_each(|ready| ready());
                return;
            }
            let wanted = std::mem::take(&mut queue.wanted);
            drop(queue);
            for (variant, bits) in wanted {
                let key = (variant.id, bits);
                if self.cached(key).is_some() {
                    continue;
                }
                let Some(epoch) = self.default_epoch() else {
                    continue;
                };
                let image = (self.render)(variant, bits);
                self.store(key, epoch, image);
            }
        }
    }
}

pub(crate) fn clear_default_preview() {
    PREVIEWS.clear_default();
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

pub(crate) fn render_preview(variant: &Variant, theme_bits: u64) -> Arc<gpui::Image> {
    let side = PREVIEW_PIXELS as u32;
    let bytes = match variant.artwork {
        Some(bytes) => downscale_png(bytes, side).unwrap_or_else(|| bytes.to_vec()),
        None => theme_preview_png(theme_bits, side)
            .or_else(platform::bundle_icon_png)
            .or_else(|| downscale_png(DEFAULT_ARTWORK, side))
            .unwrap_or_else(|| DEFAULT_ARTWORK.to_vec()),
    };
    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
}

pub fn warm_previews() {
    let wanted: Vec<_> = VARIANTS
        .iter()
        .map(|variant| (variant, key_of(variant).1))
        .filter(|(variant, bits)| PREVIEWS.cached((variant.id, *bits)).is_none())
        .collect();
    if !wanted.is_empty() {
        PREVIEWS.warm(wanted, None);
    }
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
