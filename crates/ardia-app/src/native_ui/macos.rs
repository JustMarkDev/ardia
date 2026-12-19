use std::cell::{Cell, RefCell};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::WindowId;
use ardia_ui::NativeMenuItem;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSControlStateValueOff, NSControlStateValueOn,
    NSEvent, NSEventModifierFlags, NSImage, NSMenu, NSMenuItem, NSWindow, NSWindowButton,
    NSWorkspace,
};
use objc2_foundation::{NSData, NSDictionary, NSFileManager, NSSize, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

use crate::AppCoordinator;

pub struct LittleZoomIvars {
    coordinator: Weak<AppCoordinator>,
    window: WindowId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiLittleZoom"]
    #[ivars = LittleZoomIvars]
    pub struct LittleZoom;

    impl LittleZoom {
        #[unsafe(method(promoteLittleArdia:))]
        fn promote(&self, _sender: &AnyObject) {
            let Some(coordinator) = self.ivars().coordinator.upgrade() else {
                return;
            };
            let window = self.ivars().window.clone();
            coordinator.post(move |coordinator| {
                ardia_ui::UiHost::open_little_ardia_in_main(coordinator, window);
            });
        }
    }
);

static LITTLE_ZOOM_KEY: u8 = 0;

pub(crate) fn route_little_zoom(
    native: ardia_engine::NativeWindowHandle,
    coordinator: &Arc<AppCoordinator>,
    id: &WindowId,
) {
    let window = unsafe { &*native.0.cast::<NSWindow>() };
    let Some(button) = window.standardWindowButton(NSWindowButton::ZoomButton) else {
        return;
    };
    let target = LittleZoom::alloc(window.mtm()).set_ivars(LittleZoomIvars {
        coordinator: Arc::downgrade(coordinator),
        window: id.clone(),
    });
    let target: Retained<LittleZoom> = unsafe { msg_send![super(target), init] };
    unsafe {
        objc2::ffi::objc_setAssociatedObject(
            Retained::as_ptr(&button).cast::<AnyObject>().cast_mut(),
            std::ptr::addr_of!(LITTLE_ZOOM_KEY).cast(),
            Retained::as_ptr(&target).cast::<AnyObject>().cast_mut(),
            objc2::ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
        button.setTarget(Some(&target));
        button.setAction(Some(sel!(promoteLittleArdia:)));
    }
}

thread_local! {
    static CHOSEN: Cell<isize> = const { Cell::new(-1) };
    static TARGET: RefCell<Option<Retained<MenuChoice>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiMenuChoice"]
    struct MenuChoice;

    impl MenuChoice {
        #[unsafe(method(choose:))]
        fn choose(&self, sender: &NSMenuItem) {
            CHOSEN.with(|chosen| chosen.set(sender.tag()));
        }
    }
);

impl MenuChoice {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

fn target(mtm: MainThreadMarker) -> Retained<MenuChoice> {
    TARGET.with(|target| {
        target
            .borrow_mut()
            .get_or_insert_with(|| MenuChoice::new(mtm))
            .clone()
    })
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}

fn menu_image(item: &NativeMenuItem) -> Option<Retained<NSImage>> {
    if let Some(icon) = &item.image
        && let Some(image) =
            NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&icon.bytes))
    {
        let size = image.size();
        let side = size.width.max(size.height);
        if side > 0.0 {
            let scale = f64::from(ardia_theme::layout::toolbar::EXTENSION_ICON) / side;
            image.setSize(NSSize::new(size.width * scale, size.height * scale));
            return Some(image);
        }
    }
    match item.symbol.as_deref() {
        Some(name) => symbol(name),
        None => item.swatch.and_then(crate::menu_swatch::image),
    }
}

#[test]
fn the_menu_fits_a_logo_without_stretching_it() {
    let mut item = NativeMenuItem::new("extension:reader", "Reader", "puzzlepiece.extension");
    item.image = ardia_ui::primitives::favicon::encoded_data_uri(
        "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='32' height='16'><rect width='32' height='16' fill='blue'/></svg>",
    );
    let image = menu_image(&item).expect("menu image");
    assert_eq!(image.size(), NSSize::new(16., 8.));
}

fn build(
    items: &[NativeMenuItem],
    ids: &mut Vec<String>,
    choice: &MenuChoice,
    mtm: MainThreadMarker,
) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for item in items {
        if item.separator {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let title = NSString::from_str(&item.title);
        let entry = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &title,
                None,
                &NSString::from_str(&item.key),
            )
        };
        let mask = modifier_mask(&item.modifiers);
        if !mask.is_empty() {
            entry.setKeyEquivalentModifierMask(mask);
        } else if item.alternate {
            entry.setKeyEquivalentModifierMask(NSEventModifierFlags::Option);
        }
        if item.children.is_empty() {
            unsafe {
                entry.setAction(Some(sel!(choose:)));
                entry.setTarget(Some(choice as &AnyObject));
            }
            entry.setTag(ids.len() as isize);
            ids.push(item.id.clone());
        } else {
            let submenu = build(&item.children, ids, choice, mtm);
            entry.setSubmenu(Some(&submenu));
        }
        entry.setAlternate(item.alternate);
        entry.setEnabled(item.enabled);
        if let Some(name) = item.state_symbol
            && let Some(state_image) = symbol(name)
        {
            unsafe { entry.setOnStateImage(Some(&state_image)) };
        }
        entry.setState(if item.checked || item.state_symbol.is_some() {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        if let Some(image) = menu_image(item).as_deref() {
            entry.setImage(Some(image));
            keep_image_visible(&entry);
        }
        menu.addItem(&entry);
    }
    menu
}

fn modifier_mask(names: &[String]) -> NSEventModifierFlags {
    let mut mask = NSEventModifierFlags::empty();
    for name in names {
        mask |= match name.as_str() {
            "control" => NSEventModifierFlags::Control,
            "option" => NSEventModifierFlags::Option,
            "shift" => NSEventModifierFlags::Shift,
            "command" => NSEventModifierFlags::Command,
            "function" => NSEventModifierFlags::Function,
            _ => NSEventModifierFlags::empty(),
        };
    }
    mask
}

fn keep_image_visible(entry: &NSMenuItem) {
    let visibility = sel!(setPreferredImageVisibility:);
    let responds: bool = unsafe { msg_send![entry, respondsToSelector: visibility] };
    if responds {
        let visible: isize = 1;
        let _: () = unsafe { msg_send![entry, setPreferredImageVisibility: visible] };
    }
}

pub fn popup(
    items: &[NativeMenuItem],
    bounds: Option<gpui::Bounds<gpui::Pixels>>,
    answer: Box<dyn FnOnce(Option<String>) + Send>,
) {
    let Some(mtm) = MainThreadMarker::new() else {
        answer(None);
        return;
    };
    let choice = target(mtm);
    let mut ids = Vec::new();
    let menu = build(items, &mut ids, &choice, mtm);
    CHOSEN.with(|chosen| chosen.set(-1));
    let token = crate::counted::token();
    if let Some(bounds) = bounds {
        gpui_macos::present_popup(&menu, bounds, items.iter().position(|item| item.checked));
    } else {
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    }
    let on_close = CHOSEN.with(Cell::get);
    super::after_menu_actions(
        move |read| crate::counted::main_queue::later_under(token, Duration::ZERO, read),
        Box::new(move || {
            let chosen = CHOSEN.with(Cell::get);
            if on_close < 0 && chosen >= 0 {
                ardia_telemetry::counts::count(super::PICKS_AFTER_CLOSE);
            }
            answer(super::picked(&ids, chosen))
        }),
    );
}

pub fn file_icon_png(path: &str, points: f64) -> Option<Vec<u8>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let ns_path = NSString::from_str(path);
    let exists = NSFileManager::defaultManager().fileExistsAtPath(&ns_path);
    let icon = if exists {
        workspace.iconForFile(&ns_path)
    } else {
        let extension = std::path::Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("");
        let kind = UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            .or_else(|| UTType::typeWithIdentifier(&NSString::from_str("public.data")))?;
        workspace.iconForContentType(&kind)
    };
    icon.setSize(NSSize::new(points * 2.0, points * 2.0));
    let tiff = icon.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let properties = NSDictionary::new();
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }?;
    Some(png.to_vec())
}

pub fn move_to_trash(path: &str) -> super::Trashed {
    let manager = NSFileManager::defaultManager();
    let ns_path = NSString::from_str(path);
    if !manager.fileExistsAtPath(&ns_path) {
        return super::Trashed::NotMoved;
    }
    let url = NSURL::fileURLWithPath(&ns_path);
    let mut landed: Option<Retained<NSURL>> = None;
    if manager
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut landed))
        .is_err()
    {
        return super::Trashed::NotMoved;
    }
    super::Trashed::Moved {
        landed: landed
            .and_then(|landed| landed.path())
            .map(|path| std::path::PathBuf::from(path.to_string())),
    }
}

pub fn haptic_alignment() {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    const ALIGNMENT: isize = 1;
    const NOW: usize = 1;
    let Some(class) = AnyClass::get(c"NSHapticFeedbackManager") else {
        return;
    };
    let performer: *mut AnyObject = unsafe { msg_send![class, defaultPerformer] };
    if performer.is_null() {
        return;
    }
    let _: () =
        unsafe { msg_send![performer, performFeedbackPattern: ALIGNMENT, performanceTime: NOW] };
}

pub fn start_dictation() {
    use objc2::runtime::AnyObject;
    use objc2::sel;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApp: *mut AnyObject;
    }

    if unsafe { libc::pthread_main_np() } == 0 {
        return;
    }
    let app = unsafe { NSApp };
    if app.is_null() {
        return;
    }
    let none: *mut AnyObject = std::ptr::null_mut();
    let _: bool =
        unsafe { objc2::msg_send![app, sendAction: sel!(startDictation:), to: none, from: none] };
}

#[cfg(test)]
mod file_icon_tests {
    #[test]
    fn a_file_icon_is_drawn_as_png_bytes() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("report.pdf");
        std::fs::write(&file, b"%PDF-1.4").expect("file");
        let png = crate::native_ui::file_icon_png(&file.to_string_lossy(), 16.0).expect("an icon");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']), "PNG bytes");
    }
}
