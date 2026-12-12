use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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

pub const VARIANTS: [Variant; 14] = [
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

pub fn known(id: &str) -> bool {
    VARIANTS.iter().any(|variant| variant.id == id)
}

pub fn checked(saved: Option<&str>) -> &'static str {
    saved
        .and_then(|id| VARIANTS.iter().find(|variant| variant.id == id))
        .map_or("default", |variant| variant.id)
}

fn previews() -> &'static Mutex<HashMap<&'static str, Arc<gpui::Image>>> {
    static PREVIEWS: OnceLock<Mutex<HashMap<&'static str, Arc<gpui::Image>>>> = OnceLock::new();
    PREVIEWS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn shrink_premultiplied(image: &image::RgbaImage, pixels: u32) -> image::RgbaImage {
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

fn downscale_png(bytes: &[u8], pixels: u32) -> Option<Vec<u8>> {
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
    if let Ok(cache) = previews().lock()
        && let Some(found) = cache.get(variant.id)
    {
        return Some(Arc::clone(found));
    }
    let side = PREVIEW_PIXELS as u32;
    let bytes = match variant.artwork {
        Some(bytes) => downscale_png(bytes, side).unwrap_or_else(|| bytes.to_vec()),
        None => platform::bundle_icon_png()
            .or_else(|| downscale_png(DEFAULT_ARTWORK, side))
            .unwrap_or_else(|| DEFAULT_ARTWORK.to_vec()),
    };
    let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes));
    if let Ok(mut cache) = previews().lock() {
        let entry = cache
            .entry(variant.id)
            .or_insert_with(|| Arc::clone(&image));
        return Some(Arc::clone(entry));
    }
    Some(image)
}

pub fn warm_previews() {
    let _ = preview("default");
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

pub fn current() -> &'static str {
    if !cfg!(target_os = "macos") {
        return checked(platform::saved().as_deref());
    }
    let (_, slot) = unpack_current(CURRENT_STATE.load(Ordering::Acquire));
    let idx = if (slot as usize) < VARIANTS.len() {
        slot as usize
    } else {
        load_current_index()
    };
    VARIANTS[idx].id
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
    warm_previews();
}

pub fn restyle() {
    ardia_telemetry::counts::count("app_icon_restyles");
    platform::apply(shown(), None);
}

pub fn reappear() {
    platform::show(shown());
}

pub fn on_bundle() -> Option<&'static str> {
    platform::on_bundle(shown())
}

#[cfg(not(target_os = "macos"))]
pub fn load(data_dir: Option<std::path::PathBuf>, loaded: impl FnOnce(bool) + Send + 'static) {
    platform::load(data_dir, loaded);
}

#[cfg(all(test, not(target_os = "macos")))]
pub fn loaded_by(deadline: std::time::Instant) -> bool {
    platform::loaded_by(deadline)
}

#[cfg(not(target_os = "macos"))]
pub fn apply_to_windows(cx: &mut gpui::App, again: impl FnOnce() + Send + 'static) {
    platform::apply_to_windows(cx, again);
}

#[cfg(not(target_os = "macos"))]
pub fn saved_by(deadline: std::time::Instant) -> ardia_state::settled::Settled {
    platform::saved_by(deadline)
}

#[cfg(target_os = "macos")]
pub fn saved_by(_deadline: std::time::Instant) -> ardia_state::settled::Settled {
    ardia_state::settled::Settled::DONE
}

pub fn note() -> Option<&'static str> {
    platform::note()
}

pub fn reclaim_dock_tile() {
    if platform::clear_engine_dock_tile_view() {
        ardia_telemetry::counts::count("dock_tile_reclaims");
        platform::show(shown());
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};

    use std::ffi::c_void;
    use std::sync::atomic::AtomicU64;

    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyObject, Bool, NSObject};
    use objc2::{AnyThread, class, define_class, msg_send, sel};
    use objc2_foundation::{NSArray, NSData, NSPoint, NSRect, NSSize, NSString};

    use super::{DEFAULTS_KEY, PREVIEW_PIXELS, VARIANTS};
    use crate::bundle_icon::{
        BundleIconWriter, BundleIdentity, IconDisk, IconIdentity, IconProbe, Pick, Planned,
        Registration, Turn, WRITTEN_KEY,
    };
    use crate::dock_default::{DefaultDock, LaunchIcon};

    fn defaults() -> Option<Retained<AnyObject>> {
        unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
    }

    pub fn saved() -> Option<String> {
        let defaults = defaults()?;
        let key = NSString::from_str(DEFAULTS_KEY);
        let value: Option<Retained<NSString>> =
            unsafe { msg_send![&*defaults, stringForKey: &*key] };
        value.map(|value| value.to_string())
    }

    pub fn save(id: &str) -> bool {
        let Some(defaults) = defaults() else {
            return false;
        };
        let key = NSString::from_str(DEFAULTS_KEY);
        let value = NSString::from_str(id);
        let _: () = unsafe { msg_send![&*defaults, setObject: &*value, forKey: &*key] };
        true
    }

    fn app() -> Option<Retained<AnyObject>> {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    fn main_bundle() -> Option<Retained<AnyObject>> {
        unsafe { msg_send![class!(NSBundle), mainBundle] }
    }

    fn info_string(key: &str) -> Option<String> {
        let bundle = main_bundle()?;
        let key = NSString::from_str(key);
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
        let value = value?;
        let is_string: Bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
        is_string
            .as_bool()
            .then(|| unsafe { &*(Retained::as_ptr(&value) as *const NSString) }.to_string())
    }

    pub fn bundle_icon_name() -> Option<String> {
        info_string("CFBundleIconName")
    }

    pub fn icon_theme() -> Option<String> {
        let defaults = defaults()?;
        let key = NSString::from_str("AppleIconAppearanceTheme");
        let value: Option<Retained<NSString>> =
            unsafe { msg_send![&*defaults, stringForKey: &*key] };
        value.map(|value| value.to_string())
    }

    fn bundle_path() -> Option<PathBuf> {
        let bundle = main_bundle()?;
        let path: Option<Retained<NSString>> = unsafe { msg_send![&*bundle, bundlePath] };
        let path = PathBuf::from(path?.to_string());
        (path.extension().is_some_and(|ext| ext == "app")).then_some(path)
    }

    fn image_of(id: &str) -> Option<Retained<AnyObject>> {
        let bytes = VARIANTS
            .iter()
            .find(|variant| variant.id == id)
            .and_then(|variant| variant.artwork)?;
        let data = NSData::with_bytes(bytes);
        let alloc: objc2::rc::Allocated<AnyObject> = unsafe { msg_send![class!(NSImage), alloc] };
        unsafe { msg_send![alloc, initWithData: &*data] }
    }

    fn resource_icon() -> Option<Retained<AnyObject>> {
        let bundle = main_bundle()?;
        if let Some(configured) = bundle_icon_name() {
            let name = NSString::from_str(&configured);
            let icon: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*bundle, imageForResource: &*name] };
            if icon.is_some() {
                return icon;
            }
        }
        let name = NSString::from_str("AppIcon");
        unsafe { msg_send![&*bundle, imageForResource: &*name] }
    }

    pub fn claim_dock_tile() -> bool {
        if objc2::MainThreadMarker::new().is_none() {
            return false;
        }
        let Some(engine_dock_icon) = objc2::runtime::AnyClass::get(c"DockIcon") else {
            return false;
        };
        if engine_dock_icon
            .class_method(sel!(sharedDockIcon))
            .is_none()
        {
            return false;
        }
        let _: Option<Retained<AnyObject>> = unsafe { msg_send![engine_dock_icon, sharedDockIcon] };
        clear_engine_dock_tile_view();
        true
    }

    pub fn clear_engine_dock_tile_view() -> bool {
        if objc2::MainThreadMarker::new().is_none() {
            return false;
        }
        let Some(app) = app() else {
            return false;
        };
        let tile: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, dockTile] };
        let Some(tile) = tile else {
            return false;
        };
        let view: Option<Retained<AnyObject>> = unsafe { msg_send![&*tile, contentView] };
        let Some(view) = view else {
            return false;
        };
        let Some(engine_view) = objc2::runtime::AnyClass::get(c"DockTileView") else {
            return false;
        };
        let is_engine_view: Bool = unsafe { msg_send![&*view, isKindOfClass: engine_view] };
        if !is_engine_view.as_bool() {
            return false;
        }
        let _: () = unsafe { msg_send![&*tile, setContentView: std::ptr::null::<AnyObject>()] };
        let _: () = unsafe { msg_send![&*tile, display] };
        true
    }

    fn set_app_icon(image: Option<&AnyObject>) {
        let Some(app) = app() else {
            return;
        };
        let shown: *const AnyObject = image.map_or(std::ptr::null(), |image| image);
        let _: () = unsafe { msg_send![&*app, setApplicationIconImage: shown] };
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum BundleKind {
        App,
        AlertHelper,
        #[cfg(test)]
        Unregistered,
    }

    struct BundleDisk {
        path: PathBuf,
        identity: Option<BundleIdentity>,
        written_key: String,
        kind: BundleKind,
    }

    impl BundleDisk {
        fn pending_key(&self) -> Option<Retained<NSString>> {
            #[cfg(test)]
            if self.kind == BundleKind::Unregistered {
                return None;
            }
            Some(NSString::from_str(
                &crate::bundle_icon::refresh_pending_key(&self.written_key),
            ))
        }

        fn new(path: PathBuf, written_key: String, kind: BundleKind) -> Self {
            BundleDisk {
                identity: crate::bundle_icon::bundle_identity(&path),
                path,
                written_key,
                kind,
            }
        }
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
    }

    fn register_with_launch_services(path: &std::path::Path) -> bool {
        let url = objc2_foundation::NSURL::fileURLWithPath_isDirectory(
            &NSString::from_str(&path.to_string_lossy()),
            true,
        );
        let status = unsafe { LSRegisterURL(Retained::as_ptr(&url).cast(), 1) };
        if status != 0 {
            log::debug!(
                "[app-icon] LaunchServices didn't take the icon of {}: {status}",
                path.display()
            );
        }
        status == 0
    }

    static WORKSPACE_ICON_LOCK: Mutex<()> = Mutex::new(());

    pub fn probe(bundle: &std::path::Path) -> IconProbe {
        crate::bundle_icon::probe_icon(bundle, icns_decodes)
    }

    pub(super) fn icns_decodes(icns: &[u8]) -> bool {
        autoreleasepool(|_| {
            !objc2_app_kit::NSBitmapImageRep::imageRepsWithData(&NSData::with_bytes(icns))
                .is_empty()
        })
    }

    fn stored_pairs(key: &str) -> Vec<(String, String)> {
        autoreleasepool(|_| {
            let Some(defaults) = defaults() else {
                return Vec::new();
            };
            let key = NSString::from_str(key);
            let list: Option<Retained<NSArray<AnyObject>>> =
                unsafe { msg_send![&*defaults, arrayForKey: &*key] };
            let Some(list) = list else {
                return Vec::new();
            };
            list.iter()
                .filter_map(|pair| {
                    let is_array: Bool =
                        unsafe { msg_send![&*pair, isKindOfClass: class!(NSArray)] };
                    if !is_array.as_bool() {
                        return None;
                    }
                    let pair = unsafe { &*(Retained::as_ptr(&pair) as *const NSArray<AnyObject>) };
                    let text = |at: usize| {
                        let item = pair.iter().nth(at)?;
                        let is_string: Bool =
                            unsafe { msg_send![&*item, isKindOfClass: class!(NSString)] };
                        is_string.as_bool().then(|| {
                            unsafe { &*(Retained::as_ptr(&item) as *const NSString) }.to_string()
                        })
                    };
                    (pair.len() == 2)
                        .then(|| Some((text(0)?, text(1)?)))
                        .flatten()
                })
                .collect()
        })
    }

    fn store_pairs(key: &str, pairs: &[(String, String)]) {
        autoreleasepool(|_| {
            let Some(defaults) = defaults() else {
                return;
            };
            let key = NSString::from_str(key);
            if pairs.is_empty() {
                let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
                return;
            }
            let pairs: Vec<Retained<NSArray<NSString>>> = pairs
                .iter()
                .map(|(first, second)| {
                    NSArray::from_retained_slice(&[
                        NSString::from_str(first),
                        NSString::from_str(second),
                    ])
                })
                .collect();
            let list = NSArray::from_retained_slice(&pairs);
            let _: () = unsafe { msg_send![&*defaults, setObject: &*list, forKey: &*key] };
        });
    }

    impl IconDisk for BundleDisk {
        fn written(&self) -> Vec<(String, String)> {
            stored_pairs(&self.written_key)
        }

        fn remember(&self, written: Vec<(String, String)>) {
            store_pairs(&self.written_key, &written);
        }

        fn pick(&self) -> Option<Pick> {
            let (id, replaces) = stored_pairs(&crate::bundle_icon::pick_key(&self.path))
                .into_iter()
                .next()?;
            Some(Pick {
                id,
                replaces: (!replaces.is_empty()).then_some(replaces),
            })
        }

        fn set_pick(&self, pick: Option<&Pick>) {
            let stored: Vec<(String, String)> = pick
                .map(|pick| (pick.id.clone(), pick.replaces.clone().unwrap_or_default()))
                .into_iter()
                .collect();
            store_pairs(&crate::bundle_icon::pick_key(&self.path), &stored);
        }

        fn probe(&self) -> IconProbe {
            probe(&self.path)
        }

        fn writable(&self) -> bool {
            use std::os::unix::ffi::OsStrExt;
            std::ffi::CString::new(self.path.as_os_str().as_bytes())
                .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
        }

        fn identity(&self) -> IconIdentity {
            crate::bundle_icon::icon_identity(&self.path)
        }

        fn exclusive(&self) -> Turn<'_> {
            Turn::of(&WORKSPACE_ICON_LOCK)
        }

        fn set_icon(&self, _turn: &Turn<'_>, id: Option<&str>, planned: &Planned) -> bool {
            autoreleasepool(|_| {
                if crate::bundle_icon::has_custom_icon(&self.path)
                    && !crate::bundle_icon::has_regular_custom_icon(&self.path)
                {
                    return false;
                }
                if probe(&self.path) != planned.probe
                    || crate::bundle_icon::icon_identity(&self.path) != planned.identity
                {
                    return false;
                }
                if id.is_none() && planned.probe == IconProbe::BareFlag {
                    return crate::bundle_icon::clear_bare_custom_icon_flag(&self.path);
                }
                let image = match id {
                    Some(id) => match image_of(id) {
                        Some(image) => Some(image),
                        None => return false,
                    },
                    None => None,
                };
                let workspace: Retained<AnyObject> =
                    unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] };
                let path = NSString::from_str(&self.path.to_string_lossy());
                let shown: *const AnyObject =
                    image.as_deref().map_or(std::ptr::null(), |image| image);
                let done: Bool = unsafe {
                    msg_send![&*workspace, setIcon: shown, forFile: &*path, options: 0usize]
                };
                if self.kind == BundleKind::AlertHelper {
                    ardia_telemetry::counts::count(if done.as_bool() {
                        "app_icon_alert_helper_writes"
                    } else {
                        "app_icon_alert_helper_write_failures"
                    });
                }
                done.as_bool()
            })
        }

        fn reregister(&self) -> Registration {
            let failure = match self.kind {
                BundleKind::App => "app_icon_bundle_refresh_failures",
                BundleKind::AlertHelper => "app_icon_alert_helper_refresh_failures",
                #[cfg(test)]
                BundleKind::Unregistered => return Registration::Registered,
            };
            if !super::REGISTERS_WITH_LAUNCH_SERVICES.load(Ordering::Relaxed) {
                return Registration::Skipped;
            }
            if !crate::bundle_icon::still_names(&self.path, self.identity) {
                log::debug!(
                    "[app-icon] {} is no longer the bundle Ardia started from; not registering it",
                    self.path.display()
                );
                return Registration::Skipped;
            }
            if register_with_launch_services(&self.path) {
                Registration::Registered
            } else {
                ardia_telemetry::counts::count(failure);
                Registration::Refused
            }
        }

        fn refresh_pending(&self) -> bool {
            autoreleasepool(|_| {
                let (Some(defaults), Some(key)) = (defaults(), self.pending_key()) else {
                    return false;
                };
                let pending: Bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
                pending.as_bool()
            })
        }

        fn set_refresh_pending(&self, pending: bool) {
            autoreleasepool(|_| {
                let (Some(defaults), Some(key)) = (defaults(), self.pending_key()) else {
                    return;
                };
                if pending {
                    let _: () = unsafe { msg_send![&*defaults, setBool: Bool::YES, forKey: &*key] };
                } else {
                    let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
                }
            });
        }
    }

    fn writer() -> Option<&'static Arc<BundleIconWriter>> {
        static WRITER: OnceLock<Option<Arc<BundleIconWriter>>> = OnceLock::new();
        WRITER
            .get_or_init(|| {
                bundle_path().map(|path| {
                    BundleIconWriter::new(Arc::new(BundleDisk::new(
                        path,
                        WRITTEN_KEY.to_owned(),
                        BundleKind::App,
                    )))
                })
            })
            .as_ref()
    }

    fn helper_writers() -> &'static [Arc<BundleIconWriter>] {
        static WRITERS: OnceLock<Vec<Arc<BundleIconWriter>>> = OnceLock::new();
        WRITERS.get_or_init(|| {
            bundle_path()
                .map(|app| crate::bundle_icon::alert_helpers(&app))
                .unwrap_or_default()
                .into_iter()
                .map(|path| {
                    let written_key = crate::bundle_icon::helper_written_key(&path);
                    BundleIconWriter::new(Arc::new(BundleDisk::new(
                        path,
                        written_key,
                        BundleKind::AlertHelper,
                    )))
                })
                .collect()
        })
    }

    static LAUNCH_ICON: LaunchIcon = LaunchIcon::before_launch();

    pub const ICON_THEME_KEY: &str = "AppleIconAppearanceTheme";

    pub static ICON_STYLE_CHANGES: AtomicU64 = AtomicU64::new(0);
    pub static APPEARANCE_CHANGES: AtomicU64 = AtomicU64::new(0);
    pub const INTERFACE_THEME_CHANGED: &str = "AppleInterfaceThemeChangedNotification";

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiIconStyleWatcher"]
        pub struct IconStyleWatcher;

        impl IconStyleWatcher {
            #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
            fn observe(
                &self,
                key: Option<&NSString>,
                _object: Option<&AnyObject>,
                _change: Option<&AnyObject>,
                _context: *mut c_void,
            ) {
                if key.is_some_and(|key| key.to_string() == DEFAULTS_KEY) {
                    super::invalidate_current_cache();
                    return;
                }
                ICON_STYLE_CHANGES.fetch_add(1, Ordering::Relaxed);
                unsafe {
                    let _: () = msg_send![
                        self,
                        performSelectorOnMainThread: sel!(ardiaIconStyleChanged),
                        withObject: None::<&AnyObject>,
                        waitUntilDone: false
                    ];
                }
            }

            #[unsafe(method(ardiaIconStyleChanged))]
            fn changed(&self) {
                super::restyle();
            }

            #[unsafe(method(ardiaDefaultsChanged:))]
            fn defaults_changed(&self, _note: Option<&AnyObject>) {
                super::invalidate_current_cache();
            }

            #[unsafe(method(ardiaAppearanceChanged:))]
            fn appearance_changed(&self, _note: Option<&AnyObject>) {
                APPEARANCE_CHANGES.fetch_add(1, Ordering::Relaxed);
                if objc2::MainThreadMarker::new().is_some() {
                    super::reappear();
                    return;
                }
                unsafe {
                    let _: () = msg_send![
                        self,
                        performSelectorOnMainThread: sel!(ardiaReappear),
                        withObject: None::<&AnyObject>,
                        waitUntilDone: false
                    ];
                }
            }

            #[unsafe(method(ardiaReappear))]
            fn reappear(&self) {
                super::reappear();
            }
        }
    );

    pub fn observe_icon_style(defaults: &AnyObject) -> Option<Retained<IconStyleWatcher>> {
        let watcher: Option<Retained<IconStyleWatcher>> =
            unsafe { msg_send![IconStyleWatcher::alloc(), init] };
        let watcher = watcher?;
        let key = NSString::from_str(ICON_THEME_KEY);
        let _: () = unsafe {
            msg_send![defaults, addObserver: &*watcher, forKeyPath: &*key, options: 0usize, context: std::ptr::null_mut::<c_void>()]
        };
        Some(watcher)
    }

    pub fn observe_appearance(center: &AnyObject, watcher: &IconStyleWatcher) {
        let name = NSString::from_str(INTERFACE_THEME_CHANGED);
        let _: () = unsafe {
            msg_send![
                center,
                addObserver: watcher,
                selector: sel!(ardiaAppearanceChanged:),
                name: &*name,
                object: std::ptr::null::<AnyObject>()
            ]
        };
    }

    pub fn watch_icon_style() {
        static WATCHING: AtomicBool = AtomicBool::new(false);
        if WATCHING.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(defaults) = defaults() else {
            return;
        };
        if let Some(watcher) = observe_icon_style(&defaults) {
            let icon_key = NSString::from_str(DEFAULTS_KEY);
            let _: () = unsafe {
                msg_send![&*defaults, addObserver: &*watcher, forKeyPath: &*icon_key, options: 0usize, context: std::ptr::null_mut::<c_void>()]
            };
            let center: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
            if let Some(center) = center {
                let name = NSString::from_str("NSUserDefaultsDidChangeNotification");
                let _: () = unsafe {
                    msg_send![
                        &*center,
                        addObserver: &*watcher,
                        selector: sel!(ardiaDefaultsChanged:),
                        name: &*name,
                        object: &*defaults
                    ]
                };
            }
            let distributed: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSDistributedNotificationCenter), defaultCenter] };
            if let Some(distributed) = distributed {
                observe_appearance(&distributed, &watcher);
            }
            std::mem::forget(watcher);
        }
    }

    pub fn note_launch() {
        if let Some(path) = bundle_path() {
            let written = stored_pairs(WRITTEN_KEY);
            LAUNCH_ICON.note(DefaultDock::of_bundle(&path, &written, icns_decodes));
        }
    }

    pub fn show(id: &str) {
        LAUNCH_ICON.note_shown(id);
        match (id, LAUNCH_ICON.for_default()) {
            ("default", DefaultDock::LeaveUsersIcon) => {}
            ("default", DefaultDock::Reset) => set_app_icon(None),
            ("default", DefaultDock::BundleArtwork) => set_app_icon(resource_icon().as_deref()),
            _ => set_app_icon(image_of(id).as_deref()),
        }
    }

    pub fn apply(id: &str, picked: Option<&str>) {
        show(id);
        if !super::changes_the_bundle() {
            return;
        }
        if let Some(writer) = writer() {
            writer.sync(id, picked);
        }
        for helper in helper_writers() {
            helper.sync(id, picked);
        }
    }

    pub fn announce(id: &str) {
        let Some(bundle_id) = info_string("CFBundleIdentifier") else {
            return;
        };
        let center: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSDistributedNotificationCenter), defaultCenter] };
        let Some(center) = center else {
            return;
        };
        let name = NSString::from_str(&format!("{bundle_id}.AppIconChanged"));
        let key = NSString::from_str("icon");
        let value = NSString::from_str(id);
        let info: Retained<AnyObject> = unsafe {
            msg_send![class!(NSDictionary), dictionaryWithObject: &*value, forKey: &*key]
        };
        let _: () = unsafe {
            msg_send![&*center, postNotificationName: &*name, object: std::ptr::null::<AnyObject>(), userInfo: &*info, deliverImmediately: Bool::YES]
        };
    }

    pub fn on_bundle(shown: &str) -> Option<&'static str> {
        writer().map(|writer| writer.state_now(shown))
    }

    pub fn note() -> Option<&'static str> {
        None
    }

    pub fn bundle_icon_png() -> Option<Vec<u8>> {
        autoreleasepool(|_| {
            let icon = resource_icon()?;
            rasterize(&icon, PREVIEW_PIXELS)
        })
    }

    #[cfg(test)]
    pub fn test_disk(path: PathBuf, written_key: String) -> Arc<dyn IconDisk> {
        Arc::new(BundleDisk::new(path, written_key, BundleKind::Unregistered))
    }

    #[cfg(test)]
    pub fn test_writer(path: PathBuf, written_key: String) -> Arc<BundleIconWriter> {
        BundleIconWriter::new(Arc::new(BundleDisk::new(
            path,
            written_key,
            BundleKind::Unregistered,
        )))
    }

    fn rasterize(image: &AnyObject, pixels: isize) -> Option<Vec<u8>> {
        let space = NSString::from_str("NSDeviceRGBColorSpace");
        let allocated: *mut AnyObject = unsafe { msg_send![class!(NSBitmapImageRep), alloc] };
        let rep: *mut AnyObject = unsafe {
            msg_send![
                allocated,
                initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
                pixelsWide: pixels,
                pixelsHigh: pixels,
                bitsPerSample: 8isize,
                samplesPerPixel: 4isize,
                hasAlpha: Bool::YES,
                isPlanar: Bool::NO,
                colorSpaceName: &*space,
                bytesPerRow: 0isize,
                bitsPerPixel: 0isize
            ]
        };
        let rep = unsafe { Retained::from_raw(rep) }?;
        let context: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*rep]
        };
        let context = context?;
        let side = pixels as f64;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side));
        unsafe {
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*context];
            let _: () = msg_send![image, drawInRect: frame];
            let _: () = msg_send![&*context, flushGraphics];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        }
        let props: Retained<AnyObject> = unsafe { msg_send![class!(NSDictionary), dictionary] };
        let png: Option<Retained<NSData>> =
            unsafe { msg_send![&*rep, representationUsingType: 4usize, properties: &*props] };
        png.map(|png| png.to_vec())
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Condvar, Mutex, MutexGuard};

    use ardia_state::persistence::DataDir;
    use ardia_state::settled::Settled;

    use super::VARIANTS;
    use crate::control_scope::{ControlScope, PerScope};

    pub const CHOICE_FILE: &str = "app-icon.json";
    const MAX_CHOICE_BYTES: usize = 1024;
    const WINDOW_ICON_PIXELS: u32 = 128;
    const REFUSED_NOTE: &str = "Ardia can't change its window icon on this desktop yet.";

    #[derive(Default)]
    struct Store {
        dir: Option<DataDir>,
        loaded: bool,
        id: Option<String>,
        writes: Arc<Writes>,
        applied: Option<&'static str>,
        refused: bool,
        loads: Arc<Loads>,
    }

    #[derive(Default)]
    struct Loads {
        finished: Mutex<bool>,
        done: Condvar,
    }

    impl Loads {
        fn finish(&self) {
            *held(&self.finished) = true;
            self.done.notify_all();
        }
    }

    #[derive(Default)]
    struct Writes {
        state: Mutex<WriteState>,
        settled: Condvar,
    }

    #[derive(Default)]
    struct WriteState {
        wanted: u64,
        written: u64,
        writing: bool,
        failed: bool,
    }

    static STORE: PerScope<Store> = PerScope::new();

    #[derive(Clone, Debug)]
    pub struct PreparedIcon {
        pub image: Arc<image::RgbaImage>,
        pub taskbar: Option<PathBuf>,
        pub taskbar_failed: bool,
    }

    type Prepared = HashMap<&'static str, Option<PreparedIcon>>;

    static PREPARED: Mutex<Option<Prepared>> = Mutex::new(None);

    fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read(dir: &DataDir) -> Option<String> {
        let bytes = dir.read(CHOICE_FILE, MAX_CHOICE_BYTES).ok()??;
        let saved: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        saved.get("icon")?.as_str().map(str::to_owned)
    }

    pub fn load(dir: Option<PathBuf>, loaded: impl FnOnce(bool) + Send + 'static) {
        let dir = dir.map(DataDir::new);
        let loads = STORE.with(|store| {
            store.dir.clone_from(&dir);
            store.loads = Arc::default();
            Arc::clone(&store.loads)
        });
        let finishes = Arc::clone(&loads);
        let scope = ControlScope::current();
        let started = crate::counted::thread_under(
            "ardia-app-icon-load",
            crate::counted::token(),
            move || {
                scope.run(|| {
                    let id = dir.as_ref().and_then(read);
                    let changed = STORE.with(|store| {
                        if store.loaded {
                            return false;
                        }
                        store.loaded = true;
                        let before = super::checked(store.id.as_deref());
                        store.id = id;
                        super::checked(store.id.as_deref()) != before
                    });
                    loaded(changed);
                });
                finishes.finish();
            },
        );
        if let Err(problem) = started {
            log::warn!("[app-icon] couldn't read the saved app icon: {problem}");
            loads.finish();
        }
    }

    #[cfg(test)]
    pub fn loaded_by(deadline: std::time::Instant) -> bool {
        let loads = STORE.with(|store| Arc::clone(&store.loads));
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let (finished, _) = loads
            .done
            .wait_timeout_while(held(&loads.finished), left, |finished| !*finished)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *finished
    }

    pub fn saved() -> Option<String> {
        STORE.with(|store| store.id.clone())
    }

    pub fn save(id: &str) -> bool {
        let (dir, writes) = STORE.with(|store| {
            store.loaded = true;
            store.id = Some(id.to_owned());
            (store.dir.clone(), Arc::clone(&store.writes))
        });
        let Some(dir) = dir else {
            return true;
        };
        let starts_writer = {
            let mut state = held(&writes.state);
            state.wanted += 1;
            !std::mem::replace(&mut state.writing, true)
        };
        if starts_writer {
            start_writer(dir, writes);
        }
        true
    }

    fn start_writer(dir: DataDir, writes: Arc<Writes>) {
        let scope = ControlScope::current();
        let carried = crate::counted::carried();
        let writer = Arc::clone(&writes);
        let started = std::thread::Builder::new()
            .name("ardia-app-icon-save".into())
            .spawn(move || {
                let _counting = carried.enter();
                scope.run(|| write_until_settled(&dir, &writer));
            });
        if let Err(problem) = started {
            log::warn!("[app-icon] couldn't save the app icon: {problem}");
            ardia_telemetry::counts::count("app_icon_save_failures");
            let mut state = held(&writes.state);
            state.written = state.wanted;
            state.writing = false;
            state.failed = true;
            writes.settled.notify_all();
        }
    }

    fn write_until_settled(dir: &DataDir, writes: &Writes) {
        loop {
            let target = {
                let mut state = held(&writes.state);
                if state.written == state.wanted {
                    state.writing = false;
                    writes.settled.notify_all();
                    return;
                }
                state.wanted
            };
            let written = saved().is_none_or(|id| {
                let bytes = serde_json::json!({ "icon": id }).to_string();
                dir.write_atomic(CHOICE_FILE, bytes.as_bytes())
                    .inspect_err(|problem| {
                        log::warn!("[app-icon] couldn't save the app icon: {problem}");
                        ardia_telemetry::counts::count("app_icon_save_failures");
                    })
                    .is_ok()
            });
            let mut state = held(&writes.state);
            state.written = target;
            state.failed = !written;
            writes.settled.notify_all();
        }
    }

    pub fn saved_by(deadline: std::time::Instant) -> Settled {
        let writes = STORE.with(|store| Arc::clone(&store.writes));
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let (state, _) = writes
            .settled
            .wait_timeout_while(held(&writes.state), left, |state| {
                state.written != state.wanted
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Settled::of(state.written == state.wanted, !state.failed)
    }

    #[cfg(test)]
    pub fn forget() {
        STORE.with(|store| {
            store.loaded = false;
            store.id = None;
        });
    }

    pub fn window_icon(id: &str) -> Option<Arc<image::RgbaImage>> {
        let artwork = VARIANTS.iter().find(|variant| variant.id == id)?.artwork?;
        let decoded = image::load_from_memory_with_format(artwork, image::ImageFormat::Png).ok()?;
        Some(Arc::new(super::shrink_premultiplied(
            &decoded.to_rgba8(),
            WINDOW_ICON_PIXELS,
        )))
    }

    pub fn taskbar_icon_file(id: &str) -> String {
        format!("app-icon-{id}.ico")
    }

    pub fn write_taskbar_icon(dir: &DataDir, id: &str) -> Option<PathBuf> {
        let bytes = super::taskbar_ico(id)?;
        let name = taskbar_icon_file(id);
        dir.write_atomic(&name, &bytes)
            .inspect_err(|problem| {
                log::warn!("[app-icon] couldn't save the {id} taskbar icon: {problem}");
            })
            .ok()?;
        dir.path(&name).ok()
    }

    #[derive(Debug)]
    pub enum Step {
        Nothing,
        Prepare(&'static str),
        Apply(Option<PreparedIcon>),
    }

    pub fn next_step(shown: &'static str) -> Step {
        let wanted = (shown != "default").then_some(shown);
        let (applied, refused) = STORE.with(|store| (store.applied, store.refused));
        if refused || applied == wanted {
            return Step::Nothing;
        }
        let Some(id) = wanted else {
            return Step::Apply(None);
        };
        let mut prepared = held(&PREPARED);
        match prepared.get_or_insert_with(HashMap::new).get(id) {
            Some(Some(icon)) if icon.taskbar_failed => {
                let icon = icon.clone();
                prepared.get_or_insert_with(HashMap::new).remove(id);
                Step::Apply(Some(icon))
            }
            Some(Some(icon)) => Step::Apply(Some(icon.clone())),
            Some(None) => Step::Nothing,
            None => Step::Prepare(id),
        }
    }

    pub fn prepare(id: &'static str, ready: impl FnOnce() + Send + 'static) {
        {
            let mut prepared = held(&PREPARED);
            let prepared = prepared.get_or_insert_with(HashMap::new);
            if prepared.contains_key(id) {
                return;
            }
            prepared.insert(id, None);
        }
        let scope = ControlScope::current();
        let taskbar_dir = STORE
            .with(|store| store.dir.clone())
            .filter(|_| cfg!(target_os = "windows"));
        let started = crate::counted::thread_under(
            "ardia-app-icon-prepare",
            crate::counted::token(),
            move || {
                let icon = window_icon(id).map(|image| {
                    let taskbar = taskbar_dir
                        .as_ref()
                        .and_then(|dir| write_taskbar_icon(dir, id));
                    PreparedIcon {
                        image,
                        taskbar_failed: taskbar_dir.is_some() && taskbar.is_none(),
                        taskbar,
                    }
                });
                {
                    let mut prepared = held(&PREPARED);
                    let prepared = prepared.get_or_insert_with(HashMap::new);
                    match &icon {
                        Some(icon) => prepared.insert(id, Some(icon.clone())),
                        None => prepared.remove(id),
                    };
                }
                match icon {
                    Some(_) => scope.run(ready),
                    None => log::warn!("[app-icon] couldn't prepare the {id} window icon"),
                }
            },
        );
        if let Err(problem) = started {
            log::warn!("[app-icon] couldn't prepare the {id} window icon: {problem}");
            held(&PREPARED).get_or_insert_with(HashMap::new).remove(id);
        }
    }

    pub fn record(shown: &'static str, taken: Option<bool>) -> bool {
        STORE.with(|store| {
            store.applied = (shown != "default").then_some(shown);
            let refused_now = taken == Some(false) && !store.refused;
            store.refused |= refused_now;
            refused_now
        })
    }

    pub fn apply_to_windows(cx: &mut gpui::App, again: impl FnOnce() + Send + 'static) {
        let shown = super::shown();
        match next_step(shown) {
            Step::Nothing => {}
            Step::Prepare(id) => prepare(id, again),
            Step::Apply(icon) => {
                show_on_taskbar(icon.as_ref().and_then(|icon| icon.taskbar.clone()));
                if record(shown, cx.set_window_icon(icon.map(|icon| icon.image))) {
                    ardia_telemetry::counts::count("app_icon_window_icon_refusals");
                    cx.refresh_windows();
                }
            }
        }
    }

    fn show_on_taskbar(file: Option<PathBuf>) {
        #[cfg(target_os = "windows")]
        gpui_platform::windows_use_taskbar_icon_file(file);
        #[cfg(not(target_os = "windows"))]
        drop(file);
    }

    #[cfg(test)]
    pub fn hold_prepared(id: &'static str, icon: PreparedIcon) {
        held(&PREPARED)
            .get_or_insert_with(HashMap::new)
            .insert(id, Some(icon));
    }

    pub fn note() -> Option<&'static str> {
        STORE.with(|store| store.refused).then_some(REFUSED_NOTE)
    }

    pub fn apply(_id: &str, _picked: Option<&str>) {}

    pub fn note_launch() {}

    pub fn watch_icon_style() {}

    pub fn announce(_id: &str) {}

    pub fn icon_theme() -> Option<String> {
        None
    }

    pub fn bundle_icon_name() -> Option<String> {
        None
    }

    pub fn on_bundle(_shown: &str) -> Option<&'static str> {
        None
    }

    pub fn claim_dock_tile() -> bool {
        true
    }

    pub fn clear_engine_dock_tile_view() -> bool {
        false
    }

    pub fn show(_id: &str) {}

    pub fn bundle_icon_png() -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn the_decoder_keeps_a_real_icns_and_rejects_a_bare_header() {
        let real = std::fs::read(
            "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericApplicationIcon.icns",
        )
        .unwrap();
        assert!(platform::icns_decodes(&real));
        assert!(!platform::icns_decodes(b"icns\0\0\0\x08"));
        assert!(!platform::icns_decodes(b"icnsGOOD but not an icon"));
    }

    #[test]
    fn variants_match_the_old_list_and_unknown_ids_fall_back() {
        let ids: Vec<&str> = VARIANTS.iter().map(|variant| variant.id).collect();
        assert_eq!(ids.len(), 14);
        assert_eq!(ids[0], "default");
        assert_eq!(VARIANTS.iter().filter(|variant| variant.flat).count(), 7);
        assert!(VARIANTS.iter().skip(1).all(|variant| {
            variant
                .artwork
                .is_some_and(|art| art.starts_with(b"\x89PNG"))
        }));
        assert_eq!(checked(Some("plum")), "plum");
        assert_eq!(checked(Some("nope")), "default");
        assert_eq!(checked(None), "default");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_change_to_the_icon_style_reaches_the_watcher() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;
        use std::sync::atomic::Ordering;
        let suite = NSString::from_str(&format!("dev.ardia.w130.iconstyle.{}", std::process::id()));
        let alloc: objc2::rc::Allocated<AnyObject> =
            unsafe { msg_send![class!(NSUserDefaults), alloc] };
        let defaults: Retained<AnyObject> = unsafe { msg_send![alloc, initWithSuiteName: &*suite] };
        let watcher = platform::observe_icon_style(&defaults).expect("a watcher");
        let before = platform::ICON_STYLE_CHANGES.load(Ordering::Relaxed);
        let key = NSString::from_str(platform::ICON_THEME_KEY);
        let tinted = NSString::from_str("TintedDark");
        let _: () = unsafe { msg_send![&*defaults, setObject: &*tinted, forKey: &*key] };
        let after = platform::ICON_STYLE_CHANGES.load(Ordering::Relaxed);
        let _: () = unsafe { msg_send![&*defaults, removeObserver: &*watcher, forKeyPath: &*key] };
        let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
        let _: () = unsafe { msg_send![&*defaults, removePersistentDomainForName: &*suite] };
        assert!(
            after > before,
            "switching to Tinted reaches the watcher at once"
        );
    }

    #[test]
    fn tinted_clear_and_dev_builds_show_the_default_icon() {
        assert_eq!(shown_for("plum", None, None), "plum");
        assert_eq!(shown_for("plum", Some("TintedDark"), None), "default");
        assert_eq!(shown_for("plum", Some("ClearLight"), None), "default");
        assert_eq!(shown_for("plum", Some("RegularDark"), None), "plum");
        assert_eq!(shown_for("plum", None, Some(DEV_BUNDLE_ICON)), "default");
    }

    #[cfg(not(target_os = "macos"))]
    fn launch_in(dir: &std::path::Path) {
        let (loaded, wait) = std::sync::mpsc::channel();
        load(Some(dir.to_owned()), move |_| loaded.send(()).unwrap());
        wait.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
    }

    #[cfg(not(target_os = "macos"))]
    fn saved_in(dir: &std::path::Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(dir.join(platform::CHOICE_FILE)).unwrap()).unwrap()
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_pick_is_checked_at_once_saved_and_read_back_on_the_next_launch() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        launch_in(data.path());
        assert_eq!(current(), "default");

        set("midnight", true);
        set("plum-flat", true);
        assert_eq!(current(), "plum-flat");
        let settle_by = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert_eq!(saved_by(settle_by), ardia_state::settled::Settled::DONE);
        assert_eq!(
            saved_in(data.path()),
            serde_json::json!({ "icon": "plum-flat" })
        );

        platform::forget();
        assert_eq!(current(), "default");
        launch_in(data.path());
        assert_eq!(current(), "plum-flat");

        set("not-an-icon", true);
        assert_eq!(current(), "plum-flat");
        assert!(platform::window_icon("default").is_none());
        let icon = platform::window_icon("plum-flat").unwrap();
        assert_eq!((icon.width(), icon.height()), (128, 128));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_save_held_at_its_rename_keeps_saved_by_waiting_until_it_lands() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        launch_in(data.path());
        let (reached, resume) = ardia_state::persistence::pause_next_rename_in(data.path());
        set("ocean", true);
        reached
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the icon save reached its rename");
        let staged = std::fs::read_dir(data.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".app-icon.json.")
            });
        assert!(staged, "the held write is the icon's");
        let held = saved_by(std::time::Instant::now() + std::time::Duration::from_millis(50));
        assert!(!held.finished);
        assert!(!data.path().join(platform::CHOICE_FILE).exists());

        resume.send(()).unwrap();
        let settle_by = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert_eq!(saved_by(settle_by), ardia_state::settled::Settled::DONE);
        assert_eq!(
            saved_in(data.path()),
            serde_json::json!({ "icon": "ocean" })
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_window_icon_is_prepared_off_the_ui_thread_and_skipped_once_the_desktop_refuses_it() {
        use platform::Step;
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        launch_in(data.path());
        assert!(matches!(platform::next_step(shown()), Step::Nothing));
        assert_eq!(note(), None);

        set("noir-flat", true);
        assert!(matches!(
            platform::next_step(shown()),
            Step::Prepare("noir-flat")
        ));
        let (ready, wait) = std::sync::mpsc::channel();
        platform::prepare("noir-flat", move || ready.send(()).unwrap());
        assert!(matches!(
            platform::next_step(shown()),
            Step::Nothing | Step::Apply(_)
        ));
        wait.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        match platform::next_step(shown()) {
            Step::Apply(Some(icon)) => {
                assert_eq!((icon.image.width(), icon.image.height()), (128, 128));
                assert_eq!(
                    icon.taskbar,
                    cfg!(target_os = "windows")
                        .then(|| data.path().join(platform::taskbar_icon_file("noir-flat")))
                );
            }
            other => panic!("the prepared icon applies, not {other:?}"),
        }
        assert!(!platform::record(shown(), Some(true)));
        assert!(matches!(platform::next_step(shown()), Step::Nothing));
        assert_eq!(note(), None);

        set("default", true);
        assert!(matches!(platform::next_step(shown()), Step::Apply(None)));
        assert!(platform::record(shown(), Some(false)));
        assert_eq!(
            note(),
            Some("Ardia can't change its window icon on this desktop yet.")
        );
        set("mono-flat", true);
        assert!(matches!(platform::next_step(shown()), Step::Nothing));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_taskbar_icon_that_failed_to_save_is_written_again_the_next_time_it_is_picked() {
        use platform::{PreparedIcon, Step};
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        launch_in(data.path());
        let image = Arc::new(image::RgbaImage::new(4, 4));
        set("daylight", true);
        platform::hold_prepared(
            "daylight",
            PreparedIcon {
                image: Arc::clone(&image),
                taskbar: None,
                taskbar_failed: true,
            },
        );
        match platform::next_step(shown()) {
            Step::Apply(Some(icon)) => assert!(icon.taskbar.is_none()),
            other => panic!("the window icon still applies at once, not {other:?}"),
        }
        assert!(!platform::record(shown(), Some(true)));
        assert!(matches!(platform::next_step(shown()), Step::Nothing));

        set("default", true);
        assert!(matches!(platform::next_step(shown()), Step::Apply(None)));
        assert!(!platform::record(shown(), Some(true)));
        set("daylight", true);
        assert!(
            matches!(platform::next_step(shown()), Step::Prepare("daylight")),
            "picking it again retries the taskbar file"
        );

        platform::hold_prepared(
            "midnight-flat",
            PreparedIcon {
                image,
                taskbar: None,
                taskbar_failed: false,
            },
        );
        set("midnight-flat", true);
        assert!(matches!(platform::next_step(shown()), Step::Apply(Some(_))));
        set("default", true);
        assert!(!platform::record(shown(), Some(true)));
        set("midnight-flat", true);
        assert!(
            matches!(platform::next_step(shown()), Step::Apply(Some(_))),
            "a complete icon stays prepared"
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_picked_icon_is_saved_as_a_taskbar_icon_file_beside_the_choice() {
        let data = tempfile::tempdir().unwrap();
        let dir = ardia_state::persistence::DataDir::new(data.path());
        let file = platform::write_taskbar_icon(&dir, "ocean").unwrap();
        assert_eq!(file, data.path().join("app-icon-ocean.ico"));
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(&bytes[..4], &[0, 0, 1, 0]);
        assert!(platform::write_taskbar_icon(&dir, "default").is_none());
        assert!(!data.path().join("app-icon-default.ico").exists());
    }

    #[test]
    fn every_picked_icon_has_a_taskbar_icon_with_every_windows_size() {
        assert!(taskbar_ico("default").is_none());
        assert!(taskbar_ico("not-an-icon").is_none());
        for variant in VARIANTS.iter().filter(|variant| variant.artwork.is_some()) {
            let ico = taskbar_ico(variant.id).unwrap();
            assert_eq!(&ico[..4], &[0, 0, 1, 0], "{}", variant.id);
            let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
            assert_eq!(count, TASKBAR_ICON_SIDES.len(), "{}", variant.id);
            let sides: Vec<u32> = (0..count)
                .map(|entry| match ico[6 + entry * 16] {
                    0 => 256,
                    side => u32::from(side),
                })
                .collect();
            assert_eq!(sides, TASKBAR_ICON_SIDES.to_vec(), "{}", variant.id);
            let largest = image::load_from_memory_with_format(&ico, image::ImageFormat::Ico)
                .unwrap()
                .to_rgba8();
            assert_eq!((largest.width(), largest.height()), (256, 256));
            assert!(largest.pixels().any(|pixel| pixel[3] == 255));
        }
    }

    #[test]
    fn shrinking_keeps_the_colour_of_edges_that_fade_into_transparency() {
        let half_red = image::RgbaImage::from_fn(8, 8, |x, _| {
            if x < 4 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let small = shrink_premultiplied(&half_red, 3);
        assert!(small.pixels().any(|pixel| pixel[3] > 0 && pixel[3] < 255));
        for pixel in small.pixels() {
            match pixel[3] {
                0 => assert_eq!(pixel.0, [0, 0, 0, 0]),
                _ => assert_eq!((pixel[0] >= 250, pixel[1], pixel[2]), (true, 0, 0)),
            }
        }
        assert_eq!(shrink_premultiplied(&half_red, 8), half_red);
    }

    #[test]
    fn the_plum_icon_keeps_bright_edges_when_shrunk_for_windows_and_settings() {
        let plum = VARIANTS
            .iter()
            .find(|variant| variant.id == "plum")
            .and_then(|variant| variant.artwork)
            .unwrap();
        let source = image::load_from_memory_with_format(plum, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        let straight =
            image::imageops::resize(&source, 128, 128, image::imageops::FilterType::Triangle);
        let shrunk = shrink_premultiplied(&source, 128);
        let edge_brightness = |image: &image::RgbaImage| {
            let edges: Vec<u32> = image
                .pixels()
                .filter(|pixel| (32..224).contains(&pixel[3]))
                .map(|pixel| u32::from(pixel[0].max(pixel[1]).max(pixel[2])))
                .collect();
            assert!(!edges.is_empty(), "plum has translucent edges at 128 px");
            edges.iter().sum::<u32>() / edges.len() as u32
        };
        let opaque_brightness = {
            let opaque: Vec<u32> = shrunk
                .pixels()
                .filter(|pixel| pixel[3] == 255)
                .map(|pixel| u32::from(pixel[0].max(pixel[1]).max(pixel[2])))
                .collect();
            opaque.iter().sum::<u32>() / opaque.len() as u32
        };
        let darkened = edge_brightness(&straight);
        let kept = edge_brightness(&shrunk);
        assert!(
            kept > darkened + 20,
            "premultiplied edges {kept}, straight edges {darkened}"
        );
        assert!(
            kept * 10 >= opaque_brightness * 7,
            "edges {kept} stay near the opaque body {opaque_brightness}"
        );
    }

    #[test]
    fn stale_publication_after_invalidation_is_rejected() {
        let state = AtomicU64::new(pack_current(0, UNSET_SLOT));
        let (stale_epoch, slot) = unpack_current(state.load(Ordering::Acquire));
        assert_eq!(stale_epoch, 0);
        assert_eq!(slot, UNSET_SLOT);

        invalidate_state(&state);
        assert!(!try_publish_state(&state, stale_epoch, 2));
        let (fresh_epoch, slot) = unpack_current(state.load(Ordering::Acquire));
        assert_eq!(fresh_epoch, 1);
        assert_eq!(slot, UNSET_SLOT);

        assert!(try_publish_state(&state, fresh_epoch, 3));
        assert_eq!(unpack_current(state.load(Ordering::Acquire)), (1, 3));
        assert!(!try_publish_state(&state, fresh_epoch, 4));
    }

    #[test]
    fn every_preview_is_a_downscaled_rgba8_png() {
        let side = PREVIEW_PIXELS as u32;
        for variant in &VARIANTS {
            let image = preview(variant.id).expect("every variant has a preview");
            assert!(image.bytes.starts_with(b"\x89PNG"));
            let decoded =
                image::load_from_memory_with_format(&image.bytes, image::ImageFormat::Png)
                    .expect("valid png");
            assert_eq!(decoded.width(), side, "preview width for {}", variant.id);
            assert_eq!(decoded.height(), side, "preview height for {}", variant.id);
            assert_eq!(decoded.color(), image::ColorType::Rgba8);
        }
        let default_img = preview("default").expect("default preview");
        let plum_img = preview("plum").expect("plum preview");
        let flat_img = preview("default-flat").expect("default-flat preview");
        assert_ne!(default_img.bytes, plum_img.bytes);
        assert_ne!(default_img.bytes, flat_img.bytes);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_light_or_dark_switch_reaches_the_watcher() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{AnyThread, class, msg_send};
        use objc2_foundation::NSString;
        use std::sync::atomic::Ordering;
        let center: Retained<AnyObject> = unsafe { msg_send![class!(NSNotificationCenter), new] };
        let watcher: Retained<platform::IconStyleWatcher> =
            unsafe { msg_send![platform::IconStyleWatcher::alloc(), init] };
        platform::observe_appearance(&center, &watcher);
        let before = platform::APPEARANCE_CHANGES.load(Ordering::Relaxed);
        let name = NSString::from_str(platform::INTERFACE_THEME_CHANGED);
        let _: () = unsafe {
            msg_send![&*center, postNotificationName: &*name, object: std::ptr::null::<AnyObject>()]
        };
        let after = platform::APPEARANCE_CHANGES.load(Ordering::Relaxed);
        let _: () = unsafe { msg_send![&*center, removeObserver: &*watcher] };
        assert!(
            after > before,
            "a light or dark switch redraws the Dock icon"
        );
    }

    #[cfg(target_os = "macos")]
    fn forget_defaults(keys: &[String]) {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;
        let defaults: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
        if let Some(defaults) = defaults {
            for key in keys {
                let key = NSString::from_str(key);
                let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pick_made_under_tinted_replaces_a_finder_icon_after_a_relaunch() {
        use crate::bundle_icon::{IconProbe, pick_key};
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Picked.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let pid = std::process::id();
        let users_key = format!("ACAppIconWritten.TestUsersIcon.{pid}");
        let ours_key = format!("ACAppIconWritten.TestPickedUnderTinted.{pid}");
        let keys = [users_key.clone(), ours_key.clone(), pick_key(&bundle)];
        forget_defaults(&keys);

        let users = platform::test_writer(bundle.clone(), users_key);
        users
            .sync("noir", Some("noir"))
            .expect("sync starts")
            .join()
            .unwrap();
        let IconProbe::Valid(users_icon) = platform::probe(&bundle) else {
            panic!("the stand-in for the user's Finder icon was written");
        };

        let picked = platform::test_writer(bundle.clone(), ours_key.clone());
        let worker = picked.sync("default", Some("plum")).expect("sync starts");
        assert_eq!(
            platform::test_writer(bundle.clone(), ours_key.clone())
                .waiting_pick()
                .map(|pick| pick.id),
            Some("plum".into()),
            "the pick is stored before its sync runs, so a quit right after keeps it"
        );
        worker.join().unwrap();
        assert_eq!(
            picked.waiting_pick().map(|pick| pick.id),
            Some("plum".into())
        );
        assert_eq!(picked.state_now("default"), "other");
        assert_eq!(
            platform::probe(&bundle),
            IconProbe::Valid(users_icon.clone())
        );
        drop(picked);

        let relaunched = platform::test_writer(bundle.clone(), ours_key.clone());
        assert_eq!(
            relaunched.waiting_pick().map(|pick| pick.id),
            Some("plum".into())
        );
        relaunched
            .sync("plum", None)
            .expect("sync starts")
            .join()
            .unwrap();
        let state = relaunched.state_now("plum");
        let left = platform::test_writer(bundle.clone(), ours_key).waiting_pick();
        forget_defaults(&keys);
        assert_eq!(state, "picked");
        assert_ne!(platform::probe(&bundle), IconProbe::Valid(users_icon));
        assert_eq!(left, None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_repair_never_clears_a_finder_icon_set_after_the_probe() {
        use crate::bundle_icon::{IconProbe, Planned, set_custom_icon_flag};
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Raced.app");
        std::fs::create_dir_all(&bundle).unwrap();
        set_custom_icon_flag(&bundle);
        let planned = Planned {
            probe: platform::probe(&bundle),
            identity: crate::bundle_icon::icon_identity(&bundle),
        };
        assert_eq!(planned.probe, IconProbe::BareFlag);
        let pid = std::process::id();
        let users_key = format!("ACAppIconWritten.TestRacedUsers.{pid}");
        let ours_key = format!("ACAppIconWritten.TestRacedOurs.{pid}");
        let users = platform::test_writer(bundle.clone(), users_key.clone());
        users
            .sync("noir", Some("noir"))
            .expect("sync starts")
            .join()
            .unwrap();
        let users_icon = platform::probe(&bundle);
        let ours = platform::test_disk(bundle.clone(), ours_key.clone());
        let refused = ours.set_icon(&ours.exclusive(), None, &planned);
        forget_defaults(&[users_key, ours_key, crate::bundle_icon::pick_key(&bundle)]);
        assert!(matches!(users_icon, IconProbe::Valid(_)));
        assert!(!refused);
        assert_eq!(platform::probe(&bundle), users_icon);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bare_flag_repair_refuses_once_finder_starts_an_icon_file() {
        use crate::bundle_icon::{IconProbe, Planned, custom_icon_path, set_custom_icon_flag};
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Installing.app");
        std::fs::create_dir_all(&bundle).unwrap();
        set_custom_icon_flag(&bundle);
        let planned = Planned {
            probe: platform::probe(&bundle),
            identity: crate::bundle_icon::icon_identity(&bundle),
        };
        assert_eq!(planned.probe, IconProbe::BareFlag);
        std::fs::write(custom_icon_path(&bundle), []).unwrap();
        let key = format!("ACAppIconWritten.TestInstalling.{}", std::process::id());
        let disk = platform::test_disk(bundle.clone(), key);
        let cleared = disk.set_icon(&disk.exclusive(), None, &planned);
        assert!(!cleared);
        assert!(custom_icon_path(&bundle).exists());
        assert!(crate::bundle_icon::has_custom_icon_flag(&bundle));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_custom_icon_flag_left_without_its_icon_is_cleared_at_launch() {
        use crate::bundle_icon::{IconProbe, has_custom_icon_flag, set_custom_icon_flag};
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Flagged.app");
        std::fs::create_dir_all(&bundle).unwrap();
        set_custom_icon_flag(&bundle);
        assert_eq!(platform::probe(&bundle), IconProbe::BareFlag);
        let key = format!("ACAppIconWritten.TestFlagOnly.{}", std::process::id());
        let writer = platform::test_writer(bundle.clone(), key.clone());
        writer
            .sync("default", None)
            .expect("sync starts")
            .join()
            .unwrap();
        forget_defaults(&[key]);
        assert_eq!(writer.state_now("default"), "default");
        assert!(!has_custom_icon_flag(&bundle));
        assert_eq!(platform::probe(&bundle), IconProbe::None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_launch_on_default_leaves_the_users_finder_icon_and_takes_back_only_ardias() {
        use crate::bundle_icon::{pick_key, set_custom_icon_flag};
        use crate::dock_default::DefaultDock;
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Customised.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let pid = std::process::id();
        let users_key = format!("ACAppIconWritten.TestCustomisedUsers.{pid}");
        let ours_key = format!("ACAppIconWritten.TestCustomisedOurs.{pid}");
        let keys = [users_key.clone(), ours_key.clone(), pick_key(&bundle)];
        forget_defaults(&keys);
        let ours = platform::test_disk(bundle.clone(), ours_key.clone());
        let before = DefaultDock::of_bundle(&bundle, &ours.written(), platform::icns_decodes);

        platform::test_writer(bundle.clone(), users_key)
            .sync("noir", Some("noir"))
            .expect("sync starts")
            .join()
            .unwrap();
        let users = DefaultDock::of_bundle(&bundle, &ours.written(), platform::icns_decodes);

        platform::test_writer(bundle.clone(), ours_key)
            .sync("plum", Some("plum"))
            .expect("sync starts")
            .join()
            .unwrap();
        let ardias = DefaultDock::of_bundle(&bundle, &ours.written(), platform::icns_decodes);

        let flagged = dir.path().join("Flagged.app");
        std::fs::create_dir_all(&flagged).unwrap();
        set_custom_icon_flag(&flagged);
        let bare_flag = DefaultDock::of_bundle(&flagged, &ours.written(), platform::icns_decodes);

        let broken = dir.path().join("BrokenIcns.app");
        std::fs::create_dir_all(&broken).unwrap();
        let icon = crate::bundle_icon::custom_icon_path(&broken);
        std::fs::write(&icon, []).unwrap();
        let mut fork = icon.into_os_string();
        fork.push("/..namedfork/rsrc");
        std::fs::write(fork, b"....icnsBAD.....icns").unwrap();
        let broken_icns = DefaultDock::of_bundle(&broken, &[], platform::icns_decodes);
        forget_defaults(&keys);
        assert_eq!(before, DefaultDock::Reset);
        assert_eq!(users, DefaultDock::LeaveUsersIcon);
        assert_eq!(ardias, DefaultDock::BundleArtwork);
        assert_eq!(bare_flag, DefaultDock::BundleArtwork);
        assert_eq!(broken_icns, DefaultDock::BundleArtwork);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn concurrent_macos_bundle_icon_writes_serialize_without_crashing() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;

        let dir = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        let keys: Vec<String> = (0..3)
            .map(|i| format!("ACAppIconWritten.TestConcurrent.{pid}.{i}"))
            .collect();
        let paths: Vec<std::path::PathBuf> = (0..3)
            .map(|i| {
                let p = dir.path().join(format!("Bundle{i}.app"));
                std::fs::create_dir_all(&p).unwrap();
                p
            })
            .collect();
        let writers: Vec<Arc<crate::bundle_icon::BundleIconWriter>> = paths
            .iter()
            .zip(keys.iter())
            .map(|(p, k)| platform::test_writer(p.clone(), k.clone()))
            .collect();

        let sequence = ["midnight", "daylight", "plum", "default", "ocean", "noir"];
        let workers: Vec<std::thread::JoinHandle<()>> = std::thread::scope(|scope| {
            let issuers: Vec<_> = writers
                .iter()
                .map(|writer| {
                    scope.spawn(move || {
                        sequence
                            .iter()
                            .map(|id| Arc::clone(writer).sync(id, Some(id)).expect("sync starts"))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut workers = Vec::new();
            for issuer in issuers {
                workers.extend(issuer.join().unwrap());
            }
            workers
        });
        for worker in workers {
            worker.join().unwrap();
        }

        for (writer, path) in writers.iter().zip(paths.iter()) {
            assert_eq!(writer.state_now("noir"), "picked");
            assert!(matches!(
                platform::probe(path),
                crate::bundle_icon::IconProbe::Valid(_)
            ));
        }

        let mut damaged_keys = Vec::new();
        for (shown, chosen) in [("default", false), ("noir", true)] {
            let damaged = dir.path().join(format!("Damaged-{shown}.app"));
            std::fs::create_dir_all(&damaged).unwrap();
            let icon_file = crate::bundle_icon::custom_icon_path(&damaged);
            std::fs::write(&icon_file, b"").unwrap();
            let mut rsrc = icon_file.into_os_string();
            rsrc.push("/..namedfork/rsrc");
            let mut empty_fork = vec![0u8; 286];
            empty_fork[0..4].copy_from_slice(&256u32.to_be_bytes());
            empty_fork[4..8].copy_from_slice(&256u32.to_be_bytes());
            empty_fork[12..16].copy_from_slice(&30u32.to_be_bytes());
            empty_fork[256 + 24..256 + 26].copy_from_slice(&28u16.to_be_bytes());
            empty_fork[256 + 26..256 + 28].copy_from_slice(&30u16.to_be_bytes());
            empty_fork[256 + 28..256 + 30].copy_from_slice(&(-1i16).to_be_bytes());
            std::fs::write(&rsrc, &empty_fork).unwrap();
            assert_eq!(
                platform::probe(&damaged),
                crate::bundle_icon::IconProbe::Damaged
            );

            let damaged_key = format!("ACAppIconWritten.TestDamaged.{pid}.{shown}");
            let damaged_writer = platform::test_writer(damaged.clone(), damaged_key.clone());
            damaged_keys.push(damaged_key);
            damaged_writer
                .sync(shown, chosen.then_some(shown))
                .expect("sync starts")
                .join()
                .unwrap();
            let settled = if chosen { "picked" } else { "default" };
            assert_eq!(damaged_writer.state_now(shown), settled);
            let probed = platform::probe(&damaged);
            if chosen {
                assert!(matches!(probed, crate::bundle_icon::IconProbe::Valid(_)));
            } else {
                assert_eq!(probed, crate::bundle_icon::IconProbe::None);
            }
        }

        let defaults: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
        if let Some(defaults) = defaults {
            for key in keys.iter().chain(damaged_keys.iter()) {
                let k = NSString::from_str(key);
                let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*k] };
            }
        }
    }
}
