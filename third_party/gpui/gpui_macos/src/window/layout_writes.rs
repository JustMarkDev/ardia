mod crash_note;
mod ledger;

use crate::main_thread_marker;
use block2::RcBlock;
use core_foundation::base::CFRelease;
use core_foundation_sys::base::kCFAllocatorDefault;
use core_foundation_sys::runloop::{
    CFRunLoopActivity, CFRunLoopAddObserver, CFRunLoopGetMain, CFRunLoopObserverCreate,
    CFRunLoopObserverRef, kCFRunLoopAfterWaiting, kCFRunLoopCommonModes,
};
use futures::channel::oneshot;
use ledger::Ledger;
pub use ledger::Writer;
use objc2::{
    class, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSView, NSWindow};
use objc2_foundation::{NSArray, NSString};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    mem, ptr,
    sync::{
        Once,
        atomic::{AtomicU64, Ordering},
    },
    thread::LocalKey,
};

type BurstObserver = fn(Writer);
type ReportException = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject);

static TURN: AtomicU64 = AtomicU64::new(0);
static EXCEPTION_HOOK: Once = Once::new();

const MAX_WINDOWS_TO_SCAN: usize = 16;
const MAX_VIEWS_PER_WINDOW: usize = 512;
const PASSIVE_DIRTY_VIEWS: [&str; 3] = ["titlebar", "appkit_other", "compositor_superview"];

thread_local! {
    static ACTIVE_WINDOW: Cell<Option<usize>> = const { Cell::new(None) };
    static LAYOUT_WINDOW: Cell<Option<usize>> = const { Cell::new(None) };
    static LAST_NOTED_EXCEPTION: Cell<usize> = const { Cell::new(0) };
    static EXCEPTION_OBSERVER: Cell<Option<fn(&str)>> = const { Cell::new(None) };
    static LEDGER: RefCell<Ledger> = RefCell::new(Ledger::default());
    static BURST_OBSERVER: Cell<Option<BurstObserver>> = const { Cell::new(None) };
    static WATCHING_TURNS: Cell<Option<bool>> = const { Cell::new(None) };
    static LAYOUT_CALLBACK_DEPTH: Cell<u32> = const { Cell::new(0) };
    static WAITING_FOR_CALLBACKS: RefCell<Vec<oneshot::Sender<()>>> = const { RefCell::new(Vec::new()) };
    static DISPLAY_CALLBACK_DEPTH: Cell<u32> = const { Cell::new(0) };
}

pub(super) struct CallbackGuard {
    depth: &'static LocalKey<Cell<u32>>,
    nested: bool,
}

impl CallbackGuard {
    fn enter(depth: &'static LocalKey<Cell<u32>>) -> Self {
        let nested = in_layout_or_display_callback();
        depth.with(|depth| depth.set(depth.get().saturating_add(1)));
        Self { depth, nested }
    }

    pub(super) fn is_nested(&self) -> bool {
        self.nested
    }

    pub(super) fn record(&self, writer: Writer, window: &NSWindow) {
        record_with_reentrant(writer, ptr::from_ref(window) as usize, self.nested);
    }
}

impl Drop for CallbackGuard {
    fn drop(&mut self) {
        self.depth
            .with(|depth| depth.set(depth.get().saturating_sub(1)));
        if !in_layout_or_display_callback() {
            for waiter in WAITING_FOR_CALLBACKS.take() {
                let _ = waiter.send(());
            }
        }
    }
}

pub(super) fn enter_layout_callback() -> CallbackGuard {
    CallbackGuard::enter(&LAYOUT_CALLBACK_DEPTH)
}

pub(super) fn enter_display_callback() -> CallbackGuard {
    CallbackGuard::enter(&DISPLAY_CALLBACK_DEPTH)
}

pub(crate) fn in_layout_or_display_callback() -> bool {
    LAYOUT_CALLBACK_DEPTH.get() > 0 || DISPLAY_CALLBACK_DEPTH.get() > 0
}

pub(crate) async fn after_callbacks() {
    while in_layout_or_display_callback() {
        let (tx, rx) = oneshot::channel();
        WAITING_FOR_CALLBACKS.with_borrow_mut(|waiters| waiters.push(tx));
        let _ = rx.await;
    }
}

pub(super) fn layout_subtree(view: &NSView, layers: &[&NSView]) {
    if main_thread_marker().is_none() || in_layout_or_display_callback() || view.window().is_none()
    {
        return;
    }
    let _guard = enter_layout_callback();
    view.layoutSubtreeIfNeeded();
    for &owner in layers {
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![owner, layer] };
        if let Some(layer) = layer {
            let _: () = unsafe { msg_send![&*layer, layoutIfNeeded] };
        }
    }
}

pub(super) fn with_window_layout(window: usize, layout: impl FnOnce()) {
    struct EnclosingWindow(Option<usize>);

    impl Drop for EnclosingWindow {
        fn drop(&mut self) {
            ACTIVE_WINDOW.set(self.0);
        }
    }

    let _guard = enter_layout_callback();
    let enclosing = EnclosingWindow(ACTIVE_WINDOW.replace(Some(window)));
    LAYOUT_WINDOW.set(Some(window));
    layout();
    LAYOUT_WINDOW.set(enclosing.0.or(Some(window)));
}

pub(super) extern "C-unwind" fn window_layout(this: &AnyObject, _: Sel) {
    with_window_layout(ptr::from_ref(this) as usize, || unsafe {
        msg_send![super(this, class!(NSWindow)), layoutIfNeeded]
    });
}

pub(crate) extern "C-unwind" fn panel_layout(this: &AnyObject, _: Sel) {
    with_window_layout(ptr::from_ref(this) as usize, || unsafe {
        msg_send![super(this, class!(NSPanel)), layoutIfNeeded]
    });
}

pub(super) extern "C-unwind" fn window_update_constraints(this: &AnyObject, _: Sel) {
    with_window_layout(ptr::from_ref(this) as usize, || unsafe {
        msg_send![super(this, class!(NSWindow)), updateConstraintsIfNeeded]
    });
}

pub(crate) extern "C-unwind" fn panel_update_constraints(this: &AnyObject, _: Sel) {
    with_window_layout(ptr::from_ref(this) as usize, || unsafe {
        msg_send![super(this, class!(NSPanel)), updateConstraintsIfNeeded]
    });
}

pub fn observe_layout_exceptions(observer: Option<fn(&str)>) {
    EXCEPTION_OBSERVER.set(observer);
    if observer.is_some() && main_thread_marker().is_some() {
        let _ = watching_turns();
    }
}

pub fn observe_layout_write_bursts(observer: Option<BurstObserver>) {
    BURST_OBSERVER.set(observer);
    if observer.is_some() && main_thread_marker().is_some() {
        let _ = watching_turns();
    }
}

pub(super) fn record_in_view(writer: Writer, view: &NSView) {
    if main_thread_marker().is_none() || !watching_turns() {
        return;
    }
    let window = view
        .window()
        .map_or(0, |window| Retained::as_ptr(&window) as usize);
    note_in_ledger(writer, window, in_layout_or_display_callback());
}

pub(super) fn record_in_window(writer: Writer, window: &NSWindow) {
    record(writer, ptr::from_ref(window) as usize);
}

fn record(writer: Writer, window: usize) {
    record_with_reentrant(writer, window, in_layout_or_display_callback());
}

fn record_with_reentrant(writer: Writer, window: usize, reentrant: bool) {
    if main_thread_marker().is_none() || !watching_turns() {
        return;
    }
    note_in_ledger(writer, window, reentrant);
}

fn note_in_ledger(writer: Writer, window: usize, reentrant: bool) {
    let observer = BURST_OBSERVER.get();
    let turn = TURN.load(Ordering::Acquire);
    LEDGER.with(|ledger| {
        if let Ok(mut ledger) = ledger.try_borrow_mut() {
            ledger.note(turn, window, writer, reentrant, observer);
        }
    });
}

extern "C" fn begin_turn(
    _observer: CFRunLoopObserverRef,
    _activity: CFRunLoopActivity,
    _info: *mut c_void,
) {
    if !in_layout_or_display_callback() {
        TURN.fetch_add(1, Ordering::AcqRel);
        LAYOUT_WINDOW.set(None);
        LAST_NOTED_EXCEPTION.set(0);
        crash_note::clear();
    }
}

fn watching_turns() -> bool {
    if let Some(watching) = WATCHING_TURNS.get() {
        return watching;
    }
    let watching = unsafe {
        let observer = CFRunLoopObserverCreate(
            kCFAllocatorDefault,
            kCFRunLoopAfterWaiting,
            1,
            0,
            begin_turn,
            ptr::null_mut(),
        );
        if observer.is_null() {
            false
        } else {
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
            CFRelease(observer.cast());
            true
        }
    };
    WATCHING_TURNS.set(Some(watching));
    if watching {
        EXCEPTION_HOOK.call_once(install_exception_hook);
    }
    watching
}

pub(crate) fn classify_exception_reason(reason: &str) -> Option<&'static str> {
    if reason.contains("needing another Layout Window pass")
        || reason.contains("_postWindowNeedsLayout")
    {
        Some("layout_loop")
    } else if reason.contains("needing another Update Constraints")
        || reason.contains("_postWindowNeedsUpdateConstraints")
    {
        Some("constraints_loop")
    } else if reason.contains("layoutSubtreeIfNeeded on a view which is already being laid out") {
        Some("reentrant_layout")
    } else {
        None
    }
}

pub(crate) fn classify_view_class(name: &str) -> &'static str {
    let name = name.strip_prefix("NSKVONotifying_").unwrap_or(name);
    match name {
        "GPUILiquidGlassView" | "GPUILiquidGlassVibrancyView" | "NSGlassEffectView" => {
            "liquid_glass"
        }
        "GPUILiquidGlassGroupView"
        | "GPUILiquidGlassGroupContainerView"
        | "GPUILiquidGlassSlotView"
        | "NSGlassEffectContainerView" => "glass_group",
        "GPUIVisualEffectView" | "GPUICompositedGroupView" | "GPUICompositedContentView" => {
            "visual_effect"
        }
        "GPUIBackdropBlurView"
        | "GPUIBackdropHostView"
        | "GPUIBlurredView"
        | "BlurredView"
        | "NSVisualEffectView" => "backdrop",
        "GPUIView" | "GPUIOverlayView" | "GPUIBeyondWindowView" => "gpui_view",
        "GPUINativeViewContainer" => "page_container",
        "ViewsCompositorSuperview" => "compositor_superview",
        "WebContentsViewCocoa" => "web_contents",
        "ACPageCover" => "page_cover",
        "ABPopupOriginStrip" => "popup_origin_strip",
        "ArdiaGpuiGestureTrailView" => "gesture_trail",
        _ if name.contains("NSGlassEffectView") && name.contains("ContentHolderView") => {
            "glass_content_holder"
        }
        _ if name.contains("NSGlassEffectContainerView") && name.contains("_NSCoreHostingView") => {
            "glass_group_hosting"
        }
        _ if name.contains("NSGlassEffectView") && name.contains("_NSCoreHostingView") => {
            "glass_hosting"
        }
        _ if name.contains("ThemeWidgetView") && name.contains("_NSCoreHostingView") => {
            "theme_widget_hosting"
        }
        _ if name.contains("NSScrollPocket") => "scroll_pocket",
        _ if name.contains("Titlebar")
            || name.contains("ThemeFrame")
            || name.contains("TitledFrame") =>
        {
            "titlebar"
        }
        _ if (name.starts_with("_NSTheme") && name.ends_with("Widget"))
            || name.contains("WindowButton") =>
        {
            "traffic_light"
        }
        _ if name.contains("RenderWidgetHostView") => "render_widget",
        _ if name.contains("BridgedContentView") => "bridged_content",
        _ if name.starts_with("ArdiaPiP") => "pip",
        _ if name.starts_with("WK")
            || name.starts_with("ArdiaWK")
            || name.starts_with("ArdiaWebKit")
            || name.starts_with("ArdiaGpuiAutofill") =>
        {
            "webkit"
        }
        _ if name.starts_with("_TtC7SwiftUI")
            || name.starts_with("_TtGC7SwiftUI")
            || name.starts_with("SwiftUI.") =>
        {
            "swiftui_hosting"
        }
        _ if (name.starts_with("_Tt") && name.contains("AppKit"))
            || name.starts_with("AppKit.") =>
        {
            "appkit_swift"
        }
        _ if name.starts_with("NS") || name.starts_with("_NS") => "appkit_other",
        _ => "other",
    }
}

fn find_dirty_view_category(target: Option<usize>, check_constraints: bool) -> &'static str {
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    if app.is_null() {
        return "none";
    }
    let windows: *mut AnyObject = unsafe { msg_send![app, windows] };
    if windows.is_null() {
        return "none";
    }
    let window_count: usize = unsafe { msg_send![windows, count] };
    for w_index in 0..window_count.min(MAX_WINDOWS_TO_SCAN) {
        let window: *mut AnyObject = unsafe { msg_send![windows, objectAtIndex: w_index] };
        if window.is_null() || target.is_some_and(|address| address != window as usize) {
            continue;
        }
        let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            continue;
        }
        let root: *mut AnyObject = unsafe {
            let superview: *mut AnyObject = msg_send![content, superview];
            if superview.is_null() {
                content
            } else {
                superview
            }
        };
        if let Some(category) = scan_subtree_for_dirty_view(root, check_constraints) {
            return category;
        }
    }
    "none"
}

fn scan_subtree_for_dirty_view(
    root: *mut AnyObject,
    check_constraints: bool,
) -> Option<&'static str> {
    let mut queue = Vec::with_capacity(64);
    queue.push(root);
    let mut visited = 0usize;
    let mut index = 0usize;
    let mut fallback = None;
    while index < queue.len() && visited < MAX_VIEWS_PER_WINDOW {
        let view = queue[index];
        index += 1;
        visited += 1;
        if view.is_null() {
            continue;
        }
        let dirty: Bool = unsafe {
            if check_constraints {
                msg_send![view, needsUpdateConstraints]
            } else {
                msg_send![view, needsLayout]
            }
        };
        if dirty.as_bool() {
            let class: &AnyClass = unsafe { msg_send![view, class] };
            let name = class.name().to_str().unwrap_or("");
            let category = classify_view_class(name);
            if !PASSIVE_DIRTY_VIEWS.contains(&category) {
                return Some(category);
            }
            if fallback.is_none() {
                fallback = Some(category);
            }
        }
        let subviews: *mut AnyObject = unsafe { msg_send![view, subviews] };
        if !subviews.is_null() {
            let count: usize = unsafe { msg_send![subviews, count] };
            for sub_index in 0..count {
                if queue.len() >= MAX_VIEWS_PER_WINDOW {
                    break;
                }
                let sub: *mut AnyObject = unsafe { msg_send![subviews, objectAtIndex: sub_index] };
                queue.push(sub);
            }
        }
    }
    fallback
}

pub(crate) fn note_exception_object(exception: *mut AnyObject) {
    if exception.is_null() || LAST_NOTED_EXCEPTION.get() == exception as usize {
        return;
    }
    let reason: Option<Retained<NSString>> = unsafe { msg_send![exception, reason] };
    let kind = reason
        .and_then(|reason| classify_exception_reason(&reason.to_string()))
        .or_else(|| {
            let symbols: Option<Retained<NSArray<NSString>>> =
                unsafe { msg_send![exception, callStackSymbols] };
            symbols?
                .iter()
                .take(64)
                .find_map(|symbol| classify_exception_reason(&symbol.to_string()))
        });
    let Some(kind) = kind else {
        return;
    };
    LAST_NOTED_EXCEPTION.set(exception as usize);
    let target = LAYOUT_WINDOW.get();
    let dirty = if main_thread_marker().is_some() {
        find_dirty_view_category(target, kind == "constraints_loop")
    } else {
        "none"
    };
    let turn = TURN.load(Ordering::Acquire);
    let line = LEDGER.with(|ledger| {
        ledger.try_borrow_mut().map_or_else(
            |_| ledger::Writes::default().line_with_exception(kind, dirty),
            |mut ledger| ledger.exception_line(turn, target, kind, dirty),
        )
    });
    crash_note::publish(&line);
    if let Some(observer) = EXCEPTION_OBSERVER.get() {
        observer(&line);
    }
}

#[derive(Clone, Copy)]
enum NextReport {
    Own(Imp),
    Superclass(&'static AnyClass),
}

fn install_exception_hook() {
    let application = class!(NSApplication);
    hook_exception_method(application.metaclass(), sel!(_crashOnException:));
    let app: *mut AnyObject = unsafe { msg_send![application, sharedApplication] };
    if !app.is_null() {
        let class: &'static AnyClass = unsafe { msg_send![app, class] };
        hook_exception_method(class, sel!(reportException:));
    }
}

fn hook_exception_method(class: &'static AnyClass, selector: Sel) {
    let Some(method) = class.instance_method(selector) else {
        return;
    };
    let superclass = class.superclass();
    let inherited = superclass
        .and_then(|superclass| superclass.instance_method(selector))
        .is_some_and(|above| ptr::eq(above, method));
    let next = if inherited {
        let Some(superclass) = superclass else {
            return;
        };
        NextReport::Superclass(superclass)
    } else {
        NextReport::Own(method.implementation())
    };
    let block = RcBlock::new(move |this: *mut AnyObject, exception: *mut AnyObject| {
        if main_thread_marker().is_some() {
            note_exception_object(exception);
        }
        let Some(this) = (unsafe { this.as_ref() }) else {
            return;
        };
        match next {
            NextReport::Own(original) => unsafe {
                mem::transmute::<Imp, ReportException>(original)(this, selector, exception);
            },
            NextReport::Superclass(superclass) => unsafe {
                if selector == sel!(_crashOnException:) {
                    let _: () = msg_send![super(this, superclass), _crashOnException: exception];
                } else {
                    let _: () = msg_send![super(this, superclass), reportException: exception];
                }
            },
        }
    });
    let ours = unsafe { ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) };
    if inherited {
        let types = unsafe { ffi::method_getTypeEncoding(method) };
        let class_mut = class as *const AnyClass as *mut AnyClass;
        unsafe { ffi::class_addMethod(class_mut, selector, ours, types) };
    } else {
        unsafe { method.set_implementation(ours) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nested_window_yields_the_crash_note_back_to_the_outer_window() {
        with_window_layout(7, || {
            with_window_layout(8, || assert_eq!(LAYOUT_WINDOW.get(), Some(8)));
            assert_eq!(LAYOUT_WINDOW.get(), Some(7));
        });
        assert_eq!(LAYOUT_WINDOW.get(), Some(7));
        assert!(ACTIVE_WINDOW.get().is_none());
    }

    #[test]
    fn unwinding_preserves_the_throwing_window_for_report_exception() {
        let result = std::panic::catch_unwind(|| {
            with_window_layout(7, || with_window_layout(8, || panic!("layout")));
        });
        assert!(result.is_err());
        assert_eq!(LAYOUT_WINDOW.get(), Some(8));
        assert!(ACTIVE_WINDOW.get().is_none());
        assert!(!in_layout_or_display_callback());
    }

    #[test]
    fn deferred_work_waits_for_the_outermost_callback_even_if_another_pass_starts() {
        use futures::FutureExt;

        let outer = enter_layout_callback();
        let inner = enter_display_callback();
        let mut waiting = std::pin::pin!(after_callbacks());
        assert!(waiting.as_mut().now_or_never().is_none());
        drop(inner);
        assert!(waiting.as_mut().now_or_never().is_none());
        drop(outer);
        let next = enter_display_callback();
        assert!(waiting.as_mut().now_or_never().is_none());
        drop(next);
        assert_eq!(waiting.now_or_never(), Some(()));
    }

    fn note_in_ledger_from(guard: &CallbackGuard, writer: Writer, window: usize) {
        note_in_ledger(writer, window, guard.nested);
    }

    #[test]
    fn classifies_appkit_layout_loop_exception_reasons() {
        assert_eq!(
            classify_exception_reason(
                "The window has been marked as needing another Layout Window pass, but it has already had more Layout Window passes than there are views in the window."
            ),
            Some("layout_loop")
        );
        assert_eq!(
            classify_exception_reason(
                "The window has been marked as needing another Update Constraints in Window pass"
            ),
            Some("constraints_loop")
        );
        assert_eq!(
            classify_exception_reason(
                "It's not legal to call -layoutSubtreeIfNeeded on a view which is already being laid out."
            ),
            Some("reentrant_layout")
        );
        assert_eq!(classify_exception_reason("index 3 beyond bounds"), None);
    }

    #[test]
    fn classifies_view_classes_into_fixed_privacy_safe_categories() {
        assert_eq!(classify_view_class("GPUILiquidGlassView"), "liquid_glass");
        assert_eq!(classify_view_class("NSGlassEffectView"), "liquid_glass");
        assert_eq!(
            classify_view_class("GPUILiquidGlassSlotView"),
            "glass_group"
        );
        assert_eq!(
            classify_view_class("NSGlassEffectContainerView"),
            "glass_group"
        );
        assert_eq!(classify_view_class("GPUIVisualEffectView"), "visual_effect");
        assert_eq!(classify_view_class("GPUIBackdropBlurView"), "backdrop");
        assert_eq!(classify_view_class("GPUIView"), "gpui_view");
        assert_eq!(classify_view_class("NSTitlebarContainerView"), "titlebar");
        assert_eq!(
            classify_view_class("NativeWidgetMacNSWindowTitledFrame"),
            "titlebar"
        );
        assert_eq!(classify_view_class("_NSThemeCloseWidget"), "traffic_light");
        assert_eq!(classify_view_class("_NSThemeWidget"), "traffic_light");
        assert_eq!(classify_view_class("_NSThemeZoomWidget"), "traffic_light");
        assert_eq!(
            classify_view_class("GPUINativeViewContainer"),
            "page_container"
        );
        assert_eq!(
            classify_view_class("RenderWidgetHostViewCocoa"),
            "render_widget"
        );
        assert_eq!(classify_view_class("BridgedContentView"), "bridged_content");
        assert_eq!(classify_view_class("ArdiaPiPHandle"), "pip");
        assert_eq!(classify_view_class("WKWebView"), "webkit");
        assert_eq!(classify_view_class("ArdiaWKWebView"), "webkit");
        for (name, category) in [
            ("BlurredView", "backdrop"),
            (
                "_TtCV6AppKit17NSGlassEffectView17ContentHolderView",
                "glass_content_holder",
            ),
            (
                "_TtGC6AppKit18_NSCoreHostingViewNSGlassEffectContainerViewRootView_",
                "glass_group_hosting",
            ),
            (
                "_TtGC6AppKit18_NSCoreHostingViewNSGlassEffectViewRootView_",
                "glass_hosting",
            ),
            (
                "_TtGC6AppKit18_NSCoreHostingViewThemeWidgetViewRootView_",
                "theme_widget_hosting",
            ),
            ("_NSScrollPocketView", "scroll_pocket"),
            ("WebContentsViewCocoa", "web_contents"),
            ("ACPageCover", "page_cover"),
            ("ABPopupOriginStrip", "popup_origin_strip"),
            ("ArdiaGpuiGestureTrailView", "gesture_trail"),
            ("ViewsCompositorSuperview", "compositor_superview"),
            (
                "_TtGC7SwiftUI14_NSHostingViewVS_7AnyView_",
                "swiftui_hosting",
            ),
            (
                "_TtC7SwiftUIP33_ABCDEF12PlatformViewHost",
                "swiftui_hosting",
            ),
            ("SwiftUI.PlatformViewHost", "swiftui_hosting"),
            ("_TtC6AppKit10CustomView", "appkit_swift"),
            ("AppKit.CustomView", "appkit_swift"),
            ("_TtC7Private10CustomView", "other"),
        ] {
            assert_eq!(classify_view_class(name), category, "{name}");
            assert_eq!(
                classify_view_class(&format!("NSKVONotifying_{name}")),
                category,
                "{name}"
            );
        }
        assert_eq!(classify_view_class("NSView"), "appkit_other");
        assert_eq!(classify_view_class("SomeCustomClass"), "other");
    }

    #[test]
    fn note_exception_object_records_layout_loop_breadcrumb_in_crash_note() {
        let _guard = crash_note::ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crash_note::clear();

        let name = NSString::from_str("NSGenericException");
        let reason = NSString::from_str(
            "The window has been marked as needing another Layout Window pass, but it has already had more Layout Window passes than there are views in the window.",
        );
        let exception: Retained<AnyObject> = unsafe {
            msg_send![
                class!(NSException),
                exceptionWithName: &*name,
                reason: &*reason,
                userInfo: ptr::null::<AnyObject>()
            ]
        };
        thread_local! {
            static OBSERVED: RefCell<Option<String>> = const { RefCell::new(None) };
        }
        observe_layout_exceptions(Some(|line| OBSERVED.set(Some(line.to_owned()))));
        let exception = Retained::as_ptr(&exception).cast_mut();
        begin_turn(ptr::null_mut(), 0, ptr::null_mut());
        note_exception_object(exception);
        let note = crash_note::published().expect("layout exception publishes crash note");
        assert_eq!(OBSERVED.take().as_ref(), Some(&note));
        note_exception_object(exception);
        assert!(OBSERVED.take().is_none());
        begin_turn(ptr::null_mut(), 0, ptr::null_mut());
        note_exception_object(exception);
        assert_eq!(OBSERVED.take().as_ref(), Some(&note));
        observe_layout_exceptions(None);
        begin_turn(ptr::null_mut(), 0, ptr::null_mut());
        assert!(note.starts_with("ardia-layout-writes "), "{note}");
        assert!(note.contains(" exc=layout_loop "), "{note}");
        assert!(note.contains(" dirty="), "{note}");
        crash_note::clear();
    }

    #[test]
    fn first_level_callbacks_are_not_reentrant_while_nested_ones_and_writes_are() {
        let _guard = crash_note::ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        TURN.fetch_add(1, Ordering::AcqRel);
        crash_note::clear();

        let window = 0x7651usize;
        {
            let layout = enter_layout_callback();
            note_in_ledger_from(&layout, Writer::Callback, window);
        }
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=0 glass=0 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=1 reentrant=0"
            )
        );

        {
            let layout = enter_layout_callback();
            note_in_ledger_from(&layout, Writer::AppearanceNotice, window);
        }
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=0 glass=0 effect=0 page=0 appearance=0 appearance_changes=1 callbacks=1 reentrant=0"
            )
        );

        {
            let display = enter_display_callback();
            note_in_ledger_from(&display, Writer::Callback, window);
        }
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=0 glass=0 effect=0 page=0 appearance=0 appearance_changes=1 callbacks=2 reentrant=0"
            )
        );

        note_in_ledger(
            Writer::TrafficLights,
            window,
            in_layout_or_display_callback(),
        );
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=1 glass=0 effect=0 page=0 appearance=0 appearance_changes=1 callbacks=2 reentrant=0"
            )
        );

        {
            let _outer = enter_layout_callback();
            {
                let inner = enter_layout_callback();
                note_in_ledger_from(&inner, Writer::AppearanceNotice, window);
            }
            {
                let inner_display = enter_display_callback();
                note_in_ledger_from(&inner_display, Writer::Callback, window);
            }
            note_in_ledger(
                Writer::TrafficLights,
                window,
                in_layout_or_display_callback(),
            );
        }
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=2 glass=0 effect=0 page=0 appearance=0 appearance_changes=2 callbacks=3 reentrant=3"
            )
        );

        {
            let _outer = enter_display_callback();
            {
                let inner_layout = enter_layout_callback();
                note_in_ledger_from(&inner_layout, Writer::Callback, window);
            }
            note_in_ledger(Writer::Appearance, window, in_layout_or_display_callback());
        }
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=2 glass=0 effect=0 page=0 appearance=1 appearance_changes=2 callbacks=4 reentrant=5"
            )
        );

        assert!(!in_layout_or_display_callback());
        note_in_ledger(Writer::LiquidGlass, window, in_layout_or_display_callback());
        assert_eq!(
            crash_note::published().as_deref(),
            Some(
                "ardia-layout-writes traffic=2 glass=1 effect=0 page=0 appearance=1 appearance_changes=2 callbacks=4 reentrant=5"
            )
        );
        LEDGER.take();
        crash_note::clear();
    }
}
