#[path = "macos/bundle.rs"]
mod bundle;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, class, define_class, msg_send, sel};
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    kCGColorSpaceSRGB,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};

use super::{
    CURRENT_STATE, DEFAULTS_KEY, PREVIEW_PIXELS, VARIANTS, load_current_index, unpack_current,
};
use crate::bundle_icon::WRITTEN_KEY;
use crate::control_scope::PerScope;
use crate::dock_default::{DefaultDock, DockDraws, LaunchIcon};
use ardia_theme::winter_icon::WinterIconThemeKey;
use bundle::{helper_writers, icns_decodes, stored_pairs, writer};

pub(super) mod api {
    pub use super::{current, note, saved_by};
}

pub fn current() -> &'static str {
    let (_, slot) = unpack_current(CURRENT_STATE.load(Ordering::Acquire));
    let idx = if (slot as usize) < VARIANTS.len() {
        slot as usize
    } else {
        load_current_index()
    };
    VARIANTS[idx].id
}

pub fn saved_by(_deadline: std::time::Instant) -> ardia_state::settled::Settled {
    ardia_state::settled::Settled::DONE
}

fn defaults() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
}

pub fn saved() -> Option<String> {
    let defaults = defaults()?;
    let key = NSString::from_str(DEFAULTS_KEY);
    let value: Option<Retained<NSString>> = unsafe { msg_send![&*defaults, stringForKey: &*key] };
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
    let value: Option<Retained<NSString>> = unsafe { msg_send![&*defaults, stringForKey: &*key] };
    value.map(|value| value.to_string())
}

fn bundle_path() -> Option<PathBuf> {
    let bundle = main_bundle()?;
    let path: Option<Retained<NSString>> = unsafe { msg_send![&*bundle, bundlePath] };
    let path = PathBuf::from(path?.to_string());
    (path.extension().is_some_and(|ext| ext == "app")).then_some(path)
}

const DOCK_ICON_PIXELS: u32 = 512;

fn dock_pixels(bytes: &[u8]) -> Option<CFRetained<CGImage>> {
    let mut pixels = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    for pixel in pixels.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let data = CFData::from_bytes(pixels.as_raw());
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            32,
            width * 4,
            Some(&space),
            CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0),
            Some(&provider),
            std::ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

fn dock_image(pixels: &CGImage) -> Retained<NSImage> {
    NSImage::initWithCGImage_size(NSImage::alloc(), pixels, NSSize::new(0.0, 0.0))
}

fn artwork(id: &str) -> Option<&'static [u8]> {
    VARIANTS.iter().find(|variant| variant.id == id)?.artwork
}

fn image_of(id: &str) -> Option<Retained<NSImage>> {
    dock_pixels(artwork(id)?).as_deref().map(dock_image)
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
    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    let Some(app) = app() else {
        return;
    };
    let shown: *const AnyObject = image.map_or(std::ptr::null(), |image| image);
    let _: () = unsafe { msg_send![&*app, setApplicationIconImage: shown] };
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

static DOCK_DRAWS: DockDraws = DockDraws::new();

pub fn show(id: &str) {
    let draw = DOCK_DRAWS.begin();
    LAUNCH_ICON.note_shown(id);
    match (id, LAUNCH_ICON.for_default()) {
        ("default", DefaultDock::LeaveUsersIcon) => {}
        ("default", default_dock) => match crate::app_icon_theme::active_theme_override() {
            Some(key) => draw_dock(draw, default_dock, move || tinted_pixels(key)),
            None => show_untinted(default_dock),
        },
        _ => {
            let bytes = artwork(id);
            draw_dock(draw, DefaultDock::Reset, move || dock_pixels(bytes?));
        }
    }
}

fn show_untinted(default_dock: DefaultDock) {
    match default_dock {
        DefaultDock::LeaveUsersIcon => {}
        DefaultDock::Reset => set_app_icon(None),
        DefaultDock::BundleArtwork => set_app_icon(resource_icon().as_deref()),
    }
}

fn tinted_pixels(key: WinterIconThemeKey) -> Option<CFRetained<CGImage>> {
    const CAPACITY: usize = 8;
    type Pixels = (WinterIconThemeKey, CFRetained<CGImage>);
    static CACHE: PerScope<Vec<Pixels>> = PerScope::new();
    if let Some(pixels) = CACHE.with(|cache| {
        cache
            .iter()
            .find(|(cached, _)| *cached == key)
            .map(|(_, pixels)| pixels.clone())
    }) {
        return Some(pixels);
    }
    let png = crate::app_icon_theme::themed_icon_png(key, DOCK_ICON_PIXELS)?;
    let pixels = dock_pixels(&png)?;
    CACHE.with(|cache| {
        cache.retain(|(cached, _)| *cached != key);
        if cache.len() == CAPACITY {
            cache.pop();
        }
        cache.insert(0, (key, pixels.clone()));
    });
    Some(pixels)
}

fn draw_dock(
    draw: u64,
    fallback: DefaultDock,
    prepare: impl FnOnce() -> Option<CFRetained<CGImage>> + Send + 'static,
) {
    let carried = crate::counted::carried();
    let drawing = std::thread::Builder::new()
        .name("ardia-dock-icon".into())
        .spawn(move || {
            let _counting = carried.enter();
            if !DOCK_DRAWS.is_latest(draw) {
                return;
            }
            let pixels = prepare();
            dispatch2::DispatchQueue::main().exec_async(move || {
                if !DOCK_DRAWS.is_latest(draw) {
                    return;
                }
                match pixels {
                    Some(pixels) => set_app_icon(Some(&dock_image(&pixels))),
                    None => show_untinted(fallback),
                }
            });
        });
    if drawing.is_err() {
        show_untinted(fallback);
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
    let info: Retained<AnyObject> =
        unsafe { msg_send![class!(NSDictionary), dictionaryWithObject: &*value, forKey: &*key] };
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
    let context: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*rep] };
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

#[cfg(test)]
#[path = "macos/tests.rs"]
mod tests;
