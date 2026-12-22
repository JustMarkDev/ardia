use crate::{
    BoolExt, InputKind, LatencySink, MacDisplay, MetalFrameSource, MetalFrames, NSRange,
    NSStringExt, TISCopyCurrentKeyboardInputSource, TISGetInputSourceProperty, WindowFrameSource,
    events::{platform_input_from_native, platform_input_with_gesture_phase},
    kTISPropertyInputSourceIsASCIICapable, kTISPropertyInputSourceType, kTISTypeKeyboardInputMode,
    ns_string, renderer,
};
use anyhow::Result;
use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use gpui::{
    AnyWindowHandle, BackdropLayerSpec, BackgroundExecutor, Bounds, Capslock, CursorStyle,
    DevicePixels, ExternalDragPayload, FileDropEvent, ForegroundExecutor, FrameRequestSource,
    InputLatencySample, KeyDownEvent, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformAtlas, PlatformDisplay,
    PlatformFrameSignal, PlatformInput, PlatformInputHandler, PlatformWindow, Point,
    PresentationHealth, PromptButton, PromptLevel, RequestFrameOptions, ScrollPhase, SharedString,
    Size, SystemWindowTab, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowKind, WindowParams, WindowVisibility, point, px, size,
};

use core_foundation::base::{CFRelease, CFTypeRef};
use core_foundation_sys::base::{CFEqual, CFIndex, kCFAllocatorDefault};
use core_foundation_sys::number::{CFBooleanGetValue, CFBooleanRef};
use core_foundation_sys::runloop::{
    CFRunLoopActivity, CFRunLoopAddObserver, CFRunLoopGetMain, CFRunLoopObserverCallBack,
    CFRunLoopObserverContext, CFRunLoopObserverCreate, CFRunLoopObserverRef, CFRunLoopWakeUp,
    kCFRunLoopBeforeWaiting, kCFRunLoopCommonModes,
};
use core_graphics::display::CGDirectDisplayID;
use futures::channel::oneshot;
use gpui_util::ResultExt;
use objc2::{
    AnyThread, MainThreadMarker, Message, class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertStyle, NSAppearance, NSAutoresizingMaskOptions, NSBackingStoreType, NSBeep,
    NSButton, NSColor, NSDragOperation, NSDraggingImageComponent, NSDraggingImageComponentIconKey,
    NSDraggingItem, NSEventModifierFlags, NSEventType, NSPasteboardWriting,
    NSRequestUserAttentionType, NSScreen, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSViewLayerContentsPlacement, NSViewLayerContentsRedrawPolicy, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSWindow, NSWindowAnimationBehavior,
    NSWindowButton, NSWindowCollectionBehavior, NSWindowOcclusionState, NSWindowOrderingMode,
    NSWindowStyleMask, NSWindowTitleVisibility, NSWorkspace,
};
use objc2_core_graphics::CGColor;
use objc2_foundation::{
    NSArray, NSInteger, NSNotFound, NSOperatingSystemVersion, NSPoint, NSProcessInfo, NSRect,
    NSSize, NSString, NSUInteger, NSURL, ns_string as static_ns_string,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder, UTTypePlainText};
use parking_lot::Mutex;
use raw_window_handle as rwh;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::{CStr, CString, c_void},
    mem,
    ops::Range,
    os::unix::ffi::OsStrExt,
    ptr::{self, NonNull},
    rc::{Rc, Weak},
    sync::{
        Arc, Once, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

mod backdrop;
mod commit_request;
mod composited_groups;
mod deferred_presents;
mod drawable_parking;
pub(crate) mod external_drag_source;
use external_drag_source::ExternalDragSource;
mod drawable_budget;
mod external_drop;
mod fetch_landing;
mod fetch_service;
mod first_frame;
mod frame_drawable;
#[cfg(test)]
mod frame_sequences;
pub(crate) mod gesture_forwarding;
mod gesture_present;
pub(crate) mod hosted;
pub(crate) mod key_appearance;
pub(crate) mod layout_writes;
use layout_writes::Writer;
mod debug_stall;
#[cfg(test)]
mod first_frame_liveness;
#[cfg(test)]
mod frame_liveness;
pub mod glass_controls;
mod liquid_glass;
pub(crate) mod native_views;
mod present_mode;
mod renderer_health;
mod snapshot;
mod traffic_lights;
mod underlay;
mod visual_effect;

pub(crate) const WINDOW_STATE_IVAR: &CStr = c"windowState";
use drawable_budget::PRESENT_RETRIES;

static RESTORES_WORKSPACE_AT_LAUNCH_DEFAULT: Once = Once::new();

static mut WINDOW_CLASS: *const AnyClass = ptr::null();
pub(crate) static mut PANEL_CLASS: *const AnyClass = ptr::null();
static mut VIEW_CLASS: *const AnyClass = ptr::null();
static mut WINDOW_STATE_IVAR_OFFSET: isize = 0;
static mut PANEL_STATE_IVAR_OFFSET: isize = 0;
static mut VIEW_STATE_IVAR_OFFSET: isize = 0;
static mut BLURRED_VIEW_CLASS: *const AnyClass = ptr::null();
static mut WINDOW_STATE_ARCHIVER_DELEGATE_CLASS: *const AnyClass = ptr::null();
static mut WINDOW_STATE_UNARCHIVER_CLASS: *const AnyClass = ptr::null();

static DISPLAY_GENERATION: AtomicU64 = AtomicU64::new(0);
static APPEARANCE_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn bump_display_generation() {
    DISPLAY_GENERATION.fetch_add(1, Ordering::Release);
}

pub(crate) fn bump_appearance_generation() {
    APPEARANCE_GENERATION.fetch_add(1, Ordering::Release);
}

// WindowLevel const value ref: https://docs.rs/core-graphics2/0.4.1/src/core_graphics2/window_level.rs.html
#[allow(non_upper_case_globals)]
const NSNormalWindowLevel: NSInteger = 0;
#[allow(non_upper_case_globals)]
const NSFloatingWindowLevel: NSInteger = 3;
#[allow(non_upper_case_globals)]
const NSPopUpWindowLevel: NSInteger = 101;
#[derive(PartialEq)]
pub enum UserTabbingPreference {
    Never,
    Always,
    InFullScreen,
}

pub(crate) fn ensure_classes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| unsafe { build_classes() });
}

unsafe fn build_classes() {
    unsafe {
        WINDOW_CLASS = build_window_class(c"GPUIWindow", class!(NSWindow));
        PANEL_CLASS = build_window_class(c"GPUIPanel", class!(NSPanel));
        VIEW_CLASS = {
            let mut decl = ClassBuilder::new(c"GPUIView", class!(NSView)).unwrap();
            decl.add_ivar::<*mut c_void>(WINDOW_STATE_IVAR);
            decl.add_method(sel!(dealloc), dealloc_view as extern "C" fn(_, Sel));

            decl.add_method(
                sel!(performKeyEquivalent:),
                handle_key_equivalent as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
            );
            decl.add_method(
                sel!(keyDown:),
                handle_key_down as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(keyUp:),
                handle_key_up as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(mouseDown:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(mouseUp:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(rightMouseDown:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(rightMouseUp:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(otherMouseDown:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(otherMouseUp:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(mouseMoved:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(resetCursorRects),
                reset_cursor_rects as extern "C" fn(_, Sel),
            );
            decl.add_method(
                sel!(pressureChangeWithEvent:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(mouseExited:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(magnifyWithEvent:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(mouseDragged:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(rightMouseDragged:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(otherMouseDragged:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(scrollWheel:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(swipeWithEvent:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );
            decl.add_method(
                sel!(flagsChanged:),
                handle_view_event as extern "C" fn(_, Sel, *mut AnyObject),
            );

            decl.add_method(
                sel!(makeBackingLayer),
                make_backing_layer as extern "C" fn(_, Sel) -> *mut AnyObject,
            );

            decl.add_protocol(AnyProtocol::get(c"CALayerDelegate").unwrap());
            decl.add_method(
                sel!(viewDidChangeBackingProperties),
                view_did_change_backing_properties as extern "C" fn(_, Sel),
            );
            decl.add_method(
                sel!(setFrameSize:),
                set_frame_size as extern "C" fn(_, Sel, NSSize),
            );
            decl.add_method(
                sel!(displayLayer:),
                display_layer as extern "C" fn(_, Sel, *mut AnyObject),
            );

            decl.add_protocol(AnyProtocol::get(c"NSTextInputClient").unwrap());
            decl.add_method(
                sel!(validAttributesForMarkedText),
                valid_attributes_for_marked_text as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(hasMarkedText),
                has_marked_text as extern "C" fn(_, Sel) -> Bool,
            );
            decl.add_method(
                sel!(markedRange),
                marked_range as extern "C" fn(_, Sel) -> NSRange,
            );
            decl.add_method(
                sel!(selectedRange),
                selected_range as extern "C" fn(_, Sel) -> NSRange,
            );
            decl.add_method(
                sel!(firstRectForCharacterRange:actualRange:),
                first_rect_for_character_range
                    as extern "C" fn(_, Sel, NSRange, *mut NSRange) -> NSRect,
            );
            decl.add_method(
                sel!(insertText:replacementRange:),
                insert_text as extern "C" fn(_, Sel, *mut AnyObject, NSRange),
            );
            decl.add_method(
                sel!(setMarkedText:selectedRange:replacementRange:),
                set_marked_text as extern "C" fn(_, Sel, *mut AnyObject, NSRange, NSRange),
            );
            decl.add_method(sel!(unmarkText), unmark_text as extern "C" fn(_, Sel));
            decl.add_method(
                sel!(attributedSubstringForProposedRange:actualRange:),
                attributed_substring_for_proposed_range
                    as extern "C" fn(_, Sel, NSRange, *mut NSRange) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(viewDidChangeEffectiveAppearance),
                view_did_change_effective_appearance as extern "C" fn(_, Sel),
            );

            // Suppress beep on keystrokes with modifier keys.
            decl.add_method(
                sel!(doCommandBySelector:),
                do_command_by_selector as extern "C" fn(_, Sel, Sel),
            );

            decl.add_method(
                sel!(acceptsFirstMouse:),
                accepts_first_mouse as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
            );

            decl.add_method(
                sel!(_opaqueRectForWindowMoveWhenInTitlebar),
                opaque_rect_for_window_move_when_in_titlebar as extern "C" fn(_, Sel) -> NSRect,
            );
            decl.add_method(
                sel!(accessibilityChildren),
                accessibility_children as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(accessibilityFocusedUIElement),
                accessibility_focused_ui_element as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(accessibilityHitTest:),
                accessibility_hit_test as extern "C" fn(_, Sel, NSPoint) -> *mut AnyObject,
            );

            decl.add_method(
                sel!(characterIndexForPoint:),
                character_index_for_point as extern "C" fn(_, Sel, NSPoint) -> NSUInteger,
            );
            native_views::add_view_methods(&mut decl);
            external_drop::add_view_methods(&mut decl);
            decl.register()
        };
        WINDOW_STATE_IVAR_OFFSET = (*WINDOW_CLASS)
            .instance_variable(WINDOW_STATE_IVAR)
            .expect("GPUI window state ivar")
            .offset();
        PANEL_STATE_IVAR_OFFSET = (*PANEL_CLASS)
            .instance_variable(WINDOW_STATE_IVAR)
            .expect("GPUI panel state ivar")
            .offset();
        VIEW_STATE_IVAR_OFFSET = (*VIEW_CLASS)
            .instance_variable(WINDOW_STATE_IVAR)
            .expect("GPUI view state ivar")
            .offset();
        crate::fast::composition::build_overlay_view_class();
        BLURRED_VIEW_CLASS = {
            let mut decl = ClassBuilder::new(c"BlurredView", class!(NSVisualEffectView)).unwrap();
            decl.add_method(
                sel!(initWithFrame:),
                blurred_view_init_with_frame as extern "C" fn(_, Sel, NSRect) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(updateLayer),
                blurred_view_update_layer as extern "C" fn(_, Sel),
            );
            decl.register()
        };
        WINDOW_STATE_ARCHIVER_DELEGATE_CLASS = {
            let mut decl =
                ClassBuilder::new(c"GPUIWindowStateArchiverDelegate", class!(NSObject)).unwrap();
            decl.add_method(
                sel!(archiver:willEncodeObject:),
                window_state_archiver_will_encode_object
                    as extern "C" fn(_, Sel, *mut AnyObject, *mut AnyObject) -> *mut AnyObject,
            );
            decl.register()
        };
        WINDOW_STATE_UNARCHIVER_CLASS = {
            let mut decl =
                ClassBuilder::new(c"GPUIWindowStateKeyedUnarchiver", class!(NSKeyedUnarchiver))
                    .unwrap();
            decl.add_method(
                sel!(_windowRestorationOptions),
                window_state_unarchiver_restoration_options
                    as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            decl.register()
        };
    }
}

// NSKeyedArchiverDelegate callback that skips objects which don't adopt `NSSecureCoding`
// (the window itself and its NSView hierarchy), so encoding the window's restorable state
// succeeds. AppKit still encodes the window frame and its persistent window-management
// identifier, which is what the Space restoration on relaunch keys off.
extern "C" fn window_state_archiver_will_encode_object(
    _this: &AnyObject,
    _sel: Sel,
    _archiver: *mut AnyObject,
    object: *mut AnyObject,
) -> *mut AnyObject {
    // SAFETY: `object` is whatever AppKit hands the delegate during archiving; we only send it
    // `isKindOfClass:` with valid class arguments, which is safe for any Objective-C object.
    unsafe {
        if object.is_null() {
            return object;
        }
        let is_view: Bool = msg_send![object, isKindOfClass: class!(NSView)];
        let is_window: Bool = msg_send![object, isKindOfClass: class!(NSWindow)];
        if is_view == Bool::YES || is_window == Bool::YES {
            ptr::null_mut()
        } else {
            object
        }
    }
}

// Override of the private `_windowRestorationOptions` on our NSKeyedUnarchiver subclass.
// Returning a default-initialized `NSWindowRestorationOptions` tells AppKit to restore the
// window to its original Space. This is the macOS 15+ path (FB15644170: the
// `NSWindowRestoresWorkspaceAtLaunch` user default no longer works there).
extern "C" fn window_state_unarchiver_restoration_options(
    _this: &AnyObject,
    _sel: Sel,
) -> *mut AnyObject {
    if !is_macos_version_at_least(NSOperatingSystemVersion {
        majorVersion: 15,
        minorVersion: 0,
        patchVersion: 0,
    }) {
        return ptr::null_mut();
    }
    // SAFETY: we look the class up by name and only send it `alloc`/`init`/`autorelease`, all of
    // which have the standard `-> id` signature. Returning `nil` when the class is absent is valid.
    unsafe {
        match AnyClass::get(c"NSWindowRestorationOptions") {
            Some(class) => {
                let options: *mut AnyObject = msg_send![class, alloc];
                let options: *mut AnyObject = msg_send![options, init];
                msg_send![options, autorelease]
            }
            None => ptr::null_mut(),
        }
    }
}

pub(crate) fn convert_mouse_position(position: NSPoint, view_frame: NSRect) -> Point<Pixels> {
    point(
        px((position.x - view_frame.origin.x) as f32),
        // macOS screen coordinates are relative to bottom left
        px((view_frame.origin.y + view_frame.size.height - position.y) as f32),
    )
}

/// Stores the cursor style on the active GPUI window and invalidates its cursor rects.
///
/// # Safety
///
/// This function is not thread safe. Callers must ensure this is called on the AppKit main
/// thread because it reads the active AppKit window and updates GPUI window state associated
/// with Objective-C objects.
pub(crate) unsafe fn set_active_window_cursor_style(style: CursorStyle) {
    // SAFETY: The caller guarantees AppKit main-thread access. `is_gpui_window` ensures the
    // window has our WINDOW_STATE_IVAR before reading it.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let key_window: *mut AnyObject = msg_send![app, keyWindow];
        let main_window: *mut AnyObject = msg_send![app, mainWindow];
        let Some(window_state) =
            window_state_of(key_window).or_else(|| window_state_of(main_window))
        else {
            return;
        };
        let mut window_state = window_state.lock();
        if window_state.cursor_style != style {
            window_state.cursor_style = style;
            let _: () = msg_send![
                window_state.native_window,
                invalidateCursorRectsForView: window_state.native_view.as_ptr()
            ];
        }
    }
}

unsafe fn build_window_class(name: &CStr, superclass: &AnyClass) -> *const AnyClass {
    unsafe {
        let mut decl = ClassBuilder::new(name, superclass).unwrap();
        decl.add_ivar::<*mut c_void>(WINDOW_STATE_IVAR);
        crate::fast::composition::register_window_input(&mut decl);
        decl.add_method(sel!(dealloc), dealloc_window as extern "C" fn(_, Sel));
        native_views::add_window_methods(&mut decl);
        key_appearance::add_window_methods(&mut decl, superclass);
        let (layout, update_constraints) = if superclass == class!(NSPanel) {
            (
                layout_writes::panel_layout as extern "C-unwind" fn(_, Sel),
                layout_writes::panel_update_constraints as extern "C-unwind" fn(_, Sel),
            )
        } else {
            (
                layout_writes::window_layout as extern "C-unwind" fn(_, Sel),
                layout_writes::window_update_constraints as extern "C-unwind" fn(_, Sel),
            )
        };
        decl.add_method(sel!(layoutIfNeeded), layout);
        decl.add_method(sel!(updateConstraintsIfNeeded), update_constraints);

        decl.add_method(
            sel!(canBecomeMainWindow),
            yes as extern "C" fn(_, Sel) -> Bool,
        );
        decl.add_method(
            sel!(canBecomeKeyWindow),
            yes as extern "C" fn(_, Sel) -> Bool,
        );
        decl.add_method(
            sel!(windowDidResize:),
            window_did_resize as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidChangeOcclusionState:),
            window_did_change_occlusion_state as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidEndSheet:),
            window_did_end_sheet as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowWillEnterFullScreen:),
            window_will_enter_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidFailToEnterFullScreen:),
            window_did_fail_to_enter_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidEnterFullScreen:),
            window_did_enter_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowWillExitFullScreen:),
            window_will_exit_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidFailToExitFullScreen:),
            window_did_fail_to_exit_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidExitFullScreen:),
            window_did_exit_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidMove:),
            window_did_move as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidChangeScreen:),
            window_did_change_screen as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidBecomeKey:),
            window_did_change_key_status as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowDidResignKey:),
            window_did_change_key_status as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(windowShouldClose:),
            window_should_close as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
        );

        decl.add_method(sel!(close), close_window as extern "C" fn(_, Sel));

        decl.add_method(
            sel!(draggingEntered:),
            dragging_entered as extern "C" fn(_, Sel, *mut AnyObject) -> NSDragOperation,
        );
        decl.add_method(
            sel!(draggingUpdated:),
            dragging_updated as extern "C" fn(_, Sel, *mut AnyObject) -> NSDragOperation,
        );
        decl.add_method(
            sel!(draggingExited:),
            dragging_exited as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(performDragOperation:),
            perform_drag_operation as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
        );
        decl.add_method(
            sel!(concludeDragOperation:),
            conclude_drag_operation as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(addTitlebarAccessoryViewController:),
            add_titlebar_accessory_view_controller as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(moveTabToNewWindow:),
            move_tab_to_new_window as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(mergeAllWindows:),
            merge_all_windows as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(selectNextTab:),
            select_next_tab as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(selectPreviousTab:),
            select_previous_tab as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.add_method(
            sel!(toggleTabBar:),
            toggle_tab_bar as extern "C" fn(_, Sel, *mut AnyObject),
        );

        decl.register()
    }
}

#[derive(Clone, Copy)]
struct TrafficLightFrames {
    titlebar: NSRect,
    close: NSRect,
    minimize: NSRect,
    zoom: NSRect,
}

struct TrafficLightButtons {
    close: Retained<NSButton>,
    minimize: Retained<NSButton>,
    zoom: Retained<NSButton>,
}

// `NSApplicationPresentationOptions` bits (see `NSApplication.PresentationOptions`).
const NS_APPLICATION_PRESENTATION_AUTO_HIDE_DOCK: NSUInteger = 1 << 0;
const NS_APPLICATION_PRESENTATION_AUTO_HIDE_MENU_BAR: NSUInteger = 1 << 2;

// State captured when entering simple (borderless) fullscreen, used to restore
// the window on exit.
pub(crate) struct SimpleFullscreenState {
    frame: NSRect,
    bounds: Bounds<Pixels>,
    style_mask: NSWindowStyleMask,
}

enum SimpleFullscreenPlan {
    Enter { screen_frame: NSRect },
    Exit(SimpleFullscreenState),
}

struct SimpleFullscreenAppState {
    window_count: usize,
    saved_presentation_options: NSUInteger,
}

static SIMPLE_FULLSCREEN_APP_STATE: Mutex<Option<SimpleFullscreenAppState>> = Mutex::new(None);

unsafe fn push_simple_fullscreen_presentation_options() {
    let mut app_state = SIMPLE_FULLSCREEN_APP_STATE.lock();
    match app_state.as_mut() {
        Some(app_state) => app_state.window_count += 1,
        None => unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let saved_presentation_options: NSUInteger = msg_send![app, presentationOptions];
            let _: () = msg_send![
                app,
                setPresentationOptions: NS_APPLICATION_PRESENTATION_AUTO_HIDE_DOCK
                    | NS_APPLICATION_PRESENTATION_AUTO_HIDE_MENU_BAR
            ];
            *app_state = Some(SimpleFullscreenAppState {
                window_count: 1,
                saved_presentation_options,
            });
        },
    }
}

unsafe fn pop_simple_fullscreen_presentation_options() {
    let mut app_state = SIMPLE_FULLSCREEN_APP_STATE.lock();
    if let Some(state) = app_state.as_mut() {
        state.window_count = state.window_count.saturating_sub(1);
        if state.window_count == 0 {
            unsafe {
                let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                let _: () = msg_send![
                    app,
                    setPresentationOptions: state.saved_presentation_options
                ];
            }
            *app_state = None;
        }
    }
}

unsafe fn apply_simple_fullscreen_plan(
    native_window: *mut AnyObject,
    native_view: *mut AnyObject,
    plan: SimpleFullscreenPlan,
) {
    unsafe {
        match plan {
            SimpleFullscreenPlan::Exit(saved) => {
                pop_simple_fullscreen_presentation_options();
                let _: () = msg_send![native_window, setStyleMask: saved.style_mask];
                let _: () = msg_send![native_window, setFrame: saved.frame, display: Bool::YES];
            }
            SimpleFullscreenPlan::Enter { screen_frame } => {
                push_simple_fullscreen_presentation_options();
                let _: () = msg_send![native_window, setStyleMask: NSWindowStyleMask::Borderless];
                let _: () = msg_send![native_window, setFrame: screen_frame, display: Bool::YES];
            }
        }

        // Changing the style mask makes AppKit resign the window's key status and
        // first responder, so keyboard input stops reaching the editor. Re-make the
        // window key and restore the GPUI view as first responder.
        let _: () = msg_send![native_window, makeKeyAndOrderFront: ptr::null_mut::<AnyObject>()];
        let _: Bool = msg_send![native_window, makeFirstResponder: native_view];
    }
}

/// What paces a window's frames. The choice depends only on the OS version,
/// so it is made once per window.
pub(crate) enum FrameSource {
    /// macOS 14+: a `CAMetalDisplayLink` that hands out each frame's drawable.
    Metal(Rc<MetalFrames>),
    /// Earlier systems: the shared `CVDisplayLink` registry, joined on first start.
    DisplayLink(Option<WindowFrameSource>),
}

pub(crate) struct MacWindowState {
    pub(crate) handle: AnyWindowHandle,
    pub(crate) foreground_executor: ForegroundExecutor,
    background_executor: BackgroundExecutor,
    pub(crate) native_window: *mut AnyObject,
    pub(crate) native_view: NonNull<AnyObject>,
    pub(crate) fast_composition: crate::fast::composition::MacComposition,
    blurred_view: Option<Retained<NSView>>,
    background_appearance: WindowBackgroundAppearance,
    cursor_style: CursorStyle,
    cursor_visible: Arc<AtomicBool>,
    pub(crate) frame_source: FrameSource,
    frame_demand: Rc<crate::display_link::FrameDemand>,
    pub(crate) renderer: renderer::Renderer,
    instance_buffer_pool: renderer::Context,
    drawable_parking: drawable_parking::DrawableParking,
    drawable_acquisition: frame_drawable::Acquisition,
    idle_park_task: Option<gpui::Task<()>>,
    present_mode: present_mode::PresentMode,
    link_detach_task: Option<gpui::Task<()>>,
    last_frame_at: std::time::Instant,
    first_frame: first_frame::FirstFrame,
    request_frame_callback: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    in_frame_callback: bool,
    in_commit_frame: bool,
    in_link_step: bool,
    commit_frame_drew: bool,
    dispatching_movement: bool,
    pending_material_motion: bool,
    frame_drawable_discarded: bool,
    last_present_deferred: bool,
    commit_request: commit_request::CommitRequest,
    input_latency_callback: Option<Box<dyn FnMut(InputLatencySample)>>,
    input_latency_delivery: Option<InputLatencyDelivery>,
    fetch_service: fetch_service::FetchService,
    fetch_landed: Option<fetch_landing::FetchLanded>,
    pub(crate) event_callback: Option<Box<dyn FnMut(PlatformInput) -> gpui::DispatchEventResult>>,
    activate_callback: Option<Box<dyn FnMut(bool)>>,
    idle_park_callback: Option<Box<dyn FnMut()>>,
    visibility_callback: Option<Box<dyn FnMut(WindowVisibility)>>,
    // `None` until a callback is registered, so notifications during
    // construction are not queued for delivery to a callback registered later.
    last_visibility: Option<WindowVisibility>,
    resize_callback: Option<Box<dyn FnMut(Size<Pixels>, f32)>>,
    moved_callback: Option<Box<dyn FnMut()>>,
    display_changed_callback: Option<Box<dyn FnMut()>>,
    should_close_callback: Option<Box<dyn FnMut() -> bool>>,
    close_callback: Option<Box<dyn FnOnce()>>,
    appearance_changed_callback: Option<Box<dyn FnMut()>>,
    input_handler: Option<PlatformInputHandler>,
    last_key_equivalent: Option<SeenKeyEquivalent>,
    last_left_mouse_down_event: Option<Retained<AnyObject>>,
    pub(crate) handed_window_move: Option<crate::fast::composition::HandedWindowMove>,
    pub(crate) window_move_serial: u64,
    pub(crate) synthetic_drag_counter: usize,
    traffic_light_position: Option<Point<Pixels>>,
    traffic_light_alpha: f64,
    sharing_indicator_hidden_by_us: bool,
    native_titlebar_visible: bool,
    traffic_light_frames: Option<TrafficLightFrames>,
    traffic_lights_await_sheet_end: bool,
    pending_titlebar_visibility: bool,
    pre_fullscreen_traffic_light_frames: Option<TrafficLightFrames>,
    transparent_titlebar: bool,
    previous_modifiers_changed_event: Option<PlatformInput>,
    keystroke_for_do_command: DoCommandKeystroke,
    do_command_handled: Option<bool>,
    external_files_dragged: bool,
    // Whether the next left-mouse click is also the focusing click.
    first_mouse: bool,
    // When true, the whole content view is reported as app-owned titlebar content via
    // `_opaqueRectForWindowMoveWhenInTitlebar`, so AppKit does not drag the window from
    // the titlebar or delay titlebar clicks (a delay first observed on macOS 27). Such
    // windows draw their own titlebar and move the window via `start_window_move`.
    app_owns_titlebar_drag: bool,
    fullscreen_restore_bounds: Bounds<Pixels>,
    is_entering_fullscreen: bool,
    is_exiting_fullscreen: bool,
    pub(crate) simple_fullscreen_state: Option<SimpleFullscreenState>,
    move_tab_to_new_window_callback: Option<Box<dyn FnMut()>>,
    merge_all_windows_callback: Option<Box<dyn FnMut()>>,
    select_next_tab_callback: Option<Box<dyn FnMut()>>,
    select_previous_tab_callback: Option<Box<dyn FnMut()>>,
    toggle_tab_bar_callback: Option<Box<dyn FnMut()>>,
    activated_least_once: bool,
    closed: Arc<AtomicBool>,
    pending_resize: bool,
    pending_move: bool,
    pending_appearance_change: bool,
    delivered_appearance: Option<String>,
    pending_traffic_light_layout: bool,
    title_generation: u64,
    edited_generation: u64,
    document_path_generation: u64,
    accesskit_adapter: Option<Rc<RefCell<A11yAdapter>>>,
    pending_a11y_updates: VecDeque<accesskit::TreeUpdate>,
    pending_a11y_focus: Option<bool>,
    // The parent window if this window is a sheet (Dialog kind)
    sheet_parent: Option<*mut AnyObject>,
    native_views: native_views::NativeViews,
    backdrop: Option<backdrop::Backdrop>,
    backdrop_spec: Option<BackdropLayerSpec>,
    backdrop_gradients: gpui::BackdropGradients,
    liquid_glass: Option<liquid_glass::GlassHost>,
    visual_effects: Option<visual_effect::EffectHost>,
    effect_backings_stale: bool,
    composited_groups: composited_groups::CompositedHost,
    host: Option<hosted::Host>,
    material_change_presents: u64,
    traffic_light_requests: traffic_lights::TrafficLightRequests,
    traffic_light_watch: Option<traffic_lights::TrafficLightWatch>,
    state_handle: Weak<Mutex<MacWindowState>>,
    films_while_hidden: bool,
    #[cfg(feature = "test-support")]
    refuses_display_links: bool,
    #[cfg(feature = "test-support")]
    frame_fallback_off: bool,
    #[cfg(feature = "test-support")]
    frame_fallback_served: u32,
    unpresented_frames: u32,
    unavailable_drawables: u64,
    layouts_held_for_present: u64,
    pending_drawable_size: Option<Size<DevicePixels>>,
    zoom_drawable_size: Option<Size<DevicePixels>>,
    link_frames_deferred_for_groups: u64,
    stall_recoveries: u64,
    stalled_with: gpui::StallFlags,
    debug_stall: debug_stall::DebugStall,
    deferred_presents:
        deferred_presents::DeferredPresents<renderer::DeferredPresent, native_views::Layout>,
    deferred_present_delivery: Option<deferred_presents::DeferredPresentDelivery>,
    cached_view_frame: Cell<Option<NSRect>>,
    cached_content_size: Cell<Option<Size<Pixels>>>,
    cached_bounds: Cell<Option<(u64, Bounds<Pixels>)>>,
    cached_scale_factor: Cell<Option<(u64, f32)>>,
    cached_display_id: Cell<Option<(u64, Option<CGDirectDisplayID>)>>,
    cached_refresh_interval: Cell<Option<(u64, f64)>>,
    cached_appearance: Cell<Option<(u64, WindowAppearance)>>,
    cached_is_active: Cell<Option<bool>>,
}

impl MacWindowState {
    pub(super) fn invalidate_geometry_cache(&self) {
        self.cached_view_frame.set(None);
        self.cached_content_size.set(None);
        self.cached_bounds.set(None);
    }

    fn invalidate_screen_cache(&self) {
        self.cached_view_frame.set(None);
        self.cached_bounds.set(None);
        self.cached_scale_factor.set(None);
        self.cached_display_id.set(None);
        self.cached_refresh_interval.set(None);
    }

    fn appearance(&self) -> WindowAppearance {
        let generation = APPEARANCE_GENERATION.load(Ordering::Acquire);
        if let Some((cached_gen, appearance)) = self.cached_appearance.get()
            && cached_gen == generation
        {
            return appearance;
        }
        let appearance = unsafe {
            let native_appearance: Option<Retained<NSAppearance>> =
                msg_send![self.native_window, effectiveAppearance];
            crate::window_appearance::window_appearance_from_native(native_appearance.as_deref())
        };
        self.cached_appearance.set(Some((generation, appearance)));
        appearance
    }

    fn display_id(&self) -> Option<CGDirectDisplayID> {
        let generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        if let Some((cached_gen, display_id)) = self.cached_display_id.get()
            && cached_gen == generation
        {
            return display_id;
        }
        let screen: *mut AnyObject = unsafe { msg_send![self.native_window, screen] };
        let display_id = display_id_for_screen(screen);
        self.cached_display_id.set(Some((generation, display_id)));
        display_id
    }

    pub(super) fn cached_refresh_interval(&self) -> f64 {
        let generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        if let Some((cached_gen, interval)) = self.cached_refresh_interval.get()
            && cached_gen == generation
        {
            return interval;
        }
        let screen: *mut AnyObject = unsafe { msg_send![self.native_window, screen] };
        let interval = if screen.is_null() {
            0.0
        } else {
            unsafe { msg_send![screen, minimumRefreshInterval] }
        };
        self.cached_refresh_interval
            .set(Some((generation, interval)));
        interval
    }

    fn is_active(&self) -> bool {
        if let Some(active) = self.cached_is_active.get() {
            return active;
        }
        let active = self.native_window().isKeyWindow();
        self.cached_is_active.set(Some(active));
        active
    }

    fn note_idle_park_activity(&mut self) -> bool {
        if self.closed.load(Ordering::Acquire)
            || self.films_while_hidden
            || !self.drawable_parking.can_park_idle()
        {
            return false;
        }
        self.last_frame_at = std::time::Instant::now();
        self.idle_park_task.is_none()
    }

    fn unpainted_base(&self) -> f32 {
        if self.background_appearance == WindowBackgroundAppearance::Opaque {
            0.
        } else {
            1.
        }
    }

    fn glass_appearance(&self) -> gpui::BackdropAppearance {
        let chosen = self
            .backdrop_spec
            .filter(|_| self.background_appearance == WindowBackgroundAppearance::LiquidGlass)
            .map(|spec| spec.appearance);
        liquid_glass::pinned_side(chosen, || match self.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => {
                gpui::BackdropAppearance::Dark
            }
            WindowAppearance::Light | WindowAppearance::VibrantLight => {
                gpui::BackdropAppearance::Light
            }
        })
    }

    fn back_layers(&self) -> Vec<*const NSView> {
        let blurred = self.blurred_view.as_deref().map(ptr::from_ref);
        blurred
            .into_iter()
            .chain(
                self.backdrop
                    .iter()
                    .flat_map(|backdrop| backdrop.views())
                    .map(|view| view as *const NSView),
            )
            .collect()
    }

    fn host_view(&self) -> Option<Retained<NSView>> {
        unsafe { self.native_view.cast::<NSView>().as_ref().superview() }
    }

    fn view_frame(&self) -> NSRect {
        if let Some(frame) = self.cached_view_frame.get() {
            return frame;
        }
        let view = unsafe { self.native_view.cast::<NSView>().as_ref() };
        let frame = view.convertRect_toView(view.bounds(), None);
        self.cached_view_frame.set(Some(frame));
        frame
    }

    pub(super) fn flush_pending_traffic_light(&mut self) {
        if let Some(request) = self.traffic_light_requests.pending() {
            self.apply_traffic_light_request(request);
        }
    }

    fn draws_a_frame(&self) -> bool {
        self.in_frame_callback || self.in_commit_frame || self.in_link_step
    }

    fn flush_traffic_light_no_frame_carried(&mut self) {
        if !self.closed.load(Ordering::Acquire)
            && self.unpresented_frames == 0
            && self.deferred_presents.is_empty()
        {
            self.flush_pending_traffic_light();
        }
    }

    pub(in crate::window) fn apply_traffic_light_request(
        &mut self,
        request: traffic_lights::TrafficLightRequest,
    ) {
        if let Some(position) = self.traffic_light_requests.accept(request) {
            if let Some(alpha) = request.alpha {
                self.traffic_light_alpha = f64::from(alpha);
            }
            self.traffic_light_position = Some(position);
            self.move_traffic_light();
        }
    }

    fn holds_traffic_lights_for_sheet(&mut self) -> bool {
        self.traffic_lights_await_sheet_end = sheet_holds_theme_widgets(self.native_window());
        self.traffic_lights_await_sheet_end
    }

    fn fade_traffic_lights(&mut self) {
        self.sync_sharing_indicator();
        let Some(buttons) = self.traffic_light_buttons() else {
            return;
        };
        for button in [&buttons.close, &buttons.minimize, &buttons.zoom] {
            if button.alphaValue() != self.traffic_light_alpha {
                button.setAlphaValue(self.traffic_light_alpha);
            }
        }
    }

    fn sync_sharing_indicator(&mut self) {
        let Some(indicator) = traffic_lights::sharing_indicator(self.native_window()) else {
            return;
        };
        match traffic_lights::sharing_indicator_step(
            self.traffic_light_alpha,
            indicator.isHidden(),
            self.sharing_indicator_hidden_by_us,
        ) {
            traffic_lights::SharingIndicatorStep::Hide => {
                indicator.setHidden(true);
                self.sharing_indicator_hidden_by_us = true;
            }
            traffic_lights::SharingIndicatorStep::Show => {
                indicator.setHidden(false);
                self.sharing_indicator_hidden_by_us = false;
            }
            traffic_lights::SharingIndicatorStep::Keep => {}
        }
    }

    fn take_hidden_sharing_indicator(&mut self) -> Option<Retained<NSView>> {
        if !std::mem::take(&mut self.sharing_indicator_hidden_by_us) {
            return None;
        }
        traffic_lights::sharing_indicator(self.native_window())
            .filter(|indicator| indicator.isHidden())
    }

    pub(super) fn move_traffic_light(&mut self) {
        self.fade_traffic_lights();
        if self.traffic_light_position.is_none()
            && self.traffic_light_frames.is_none()
            && !self.pending_titlebar_visibility
            && self.native_titlebar_visible
        {
            return;
        }
        if self.holds_traffic_lights_for_sheet() {
            return;
        }
        if self.pending_titlebar_visibility || !self.native_titlebar_visible {
            self.update_native_titlebar_visibility();
        }

        if let Some(traffic_light_position) = self.traffic_light_position {
            if self.is_fullscreen() && !self.is_exiting_fullscreen {
                self.restore_traffic_light();
                return;
            }

            if self.traffic_light_frames.is_none() {
                self.traffic_light_frames = self.capture_traffic_light_frames();
            }

            let window_height = Pixels::from(self.native_window().frame().size.height);
            if self.traffic_light_frames.is_some() {
                // AppKit can recreate standard buttons, so fetch the live views for each layout pass.
                let Some(buttons) = self.traffic_light_buttons() else {
                    return;
                };
                let Some(titlebar_container) = Self::titlebar_container(&buttons.close) else {
                    return;
                };
                self.watch_traffic_lights(&buttons, &titlebar_container);

                let close_frame = buttons.close.frame();
                let minimize_frame = buttons.minimize.frame();
                let button_width = Pixels::from(close_frame.size.width);
                let button_height = Pixels::from(close_frame.size.height);
                let button_padding = Pixels::from(
                    minimize_frame.origin.x - close_frame.origin.x - close_frame.size.width,
                );
                let container_height =
                    button_height + traffic_light_position.y + traffic_light_position.y;

                let mut titlebar_frame = titlebar_container.frame();
                if !window_height.to_f64().is_finite()
                    || window_height.to_f64() <= 0.
                    || !button_width.to_f64().is_finite()
                    || button_width.to_f64() <= 0.
                    || !button_height.to_f64().is_finite()
                    || button_height.to_f64() <= 0.
                    || !button_padding.to_f64().is_finite()
                    || !container_height.to_f64().is_finite()
                    || container_height.to_f64() <= 0.
                {
                    return;
                }
                titlebar_frame.size.height = container_height.to_f64();
                titlebar_frame.origin.y = (window_height - container_height).to_f64();

                let minimize_x = traffic_light_position.x + button_width + button_padding;
                let zoom_x = minimize_x + button_width + button_padding;

                let close_origin = NSPoint::new(
                    traffic_light_position.x.to_f64(),
                    traffic_light_position.y.to_f64(),
                );
                let minimize_origin =
                    NSPoint::new(minimize_x.to_f64(), traffic_light_position.y.to_f64());
                let zoom_origin = NSPoint::new(zoom_x.to_f64(), traffic_light_position.y.to_f64());
                if !finite_rect(titlebar_frame)
                    || !finite_point(close_origin)
                    || !finite_point(minimize_origin)
                    || !finite_point(zoom_origin)
                {
                    return;
                }

                if titlebar_container.frame() != titlebar_frame {
                    layout_writes::record_in_window(Writer::TrafficLights, self.native_window());
                    titlebar_container.setFrame(titlebar_frame);
                    titlebar_container.updateTrackingAreas();
                }
                if buttons.close.frame().origin != close_origin {
                    layout_writes::record_in_window(Writer::TrafficLights, self.native_window());
                    buttons.close.setFrameOrigin(close_origin);
                    buttons.close.updateTrackingAreas();
                }
                if buttons.minimize.frame().origin != minimize_origin {
                    layout_writes::record_in_window(Writer::TrafficLights, self.native_window());
                    buttons.minimize.setFrameOrigin(minimize_origin);
                    buttons.minimize.updateTrackingAreas();
                }
                if buttons.zoom.frame().origin != zoom_origin {
                    layout_writes::record_in_window(Writer::TrafficLights, self.native_window());
                    buttons.zoom.setFrameOrigin(zoom_origin);
                    buttons.zoom.updateTrackingAreas();
                }
            }
        } else {
            self.restore_traffic_light();
        }
    }

    fn watch_traffic_lights(&mut self, buttons: &TrafficLightButtons, titlebar_container: &NSView) {
        let views: [&NSView; 4] = [
            titlebar_container,
            &buttons.close,
            &buttons.minimize,
            &buttons.zoom,
        ];
        if self
            .traffic_light_watch
            .as_ref()
            .is_some_and(|watch| watch.watches(&views))
        {
            return;
        }
        let window_state = self.state_handle.clone();
        self.traffic_light_watch =
            Some(traffic_lights::TrafficLightWatch::new(&views, move || {
                put_back_traffic_lights(&window_state)
            }));
    }

    fn update_native_titlebar_visibility(&mut self) {
        self.pending_titlebar_visibility = self.holds_traffic_lights_for_sheet();
        if self.pending_titlebar_visibility {
            return;
        }
        let Some(close_button) = self
            .native_window()
            .standardWindowButton(NSWindowButton::CloseButton)
        else {
            return;
        };
        if let Some(titlebar_container) = Self::titlebar_container(&close_button) {
            let hidden = !self.native_titlebar_visible;
            if titlebar_container.isHidden() != hidden {
                layout_writes::record_in_window(Writer::TrafficLights, self.native_window());
                titlebar_container.setHidden(hidden);
            }
        }
    }

    fn apply_fullscreen_titlebar_opacity(&self) {
        let min_version = NSOperatingSystemVersion {
            majorVersion: 15,
            minorVersion: 3,
            patchVersion: 0,
        };

        if is_macos_version_at_least(min_version) {
            unsafe {
                let _: () = msg_send![self.native_window, setTitlebarAppearsTransparent: Bool::NO];
            }
        }
    }

    fn restore_windowed_titlebar_transparency(&self) {
        let min_version = NSOperatingSystemVersion {
            majorVersion: 15,
            minorVersion: 3,
            patchVersion: 0,
        };

        if is_macos_version_at_least(min_version) && self.transparent_titlebar {
            unsafe {
                let _: () = msg_send![self.native_window, setTitlebarAppearsTransparent: Bool::YES];
            }
        }
    }

    fn capture_traffic_light_frames(&self) -> Option<TrafficLightFrames> {
        let buttons = self.traffic_light_buttons()?;
        let titlebar_container = Self::titlebar_container(&buttons.close)?;
        let frames = TrafficLightFrames {
            titlebar: titlebar_container.frame(),
            close: buttons.close.frame(),
            minimize: buttons.minimize.frame(),
            zoom: buttons.zoom.frame(),
        };
        (finite_rect(frames.titlebar)
            && finite_rect(frames.close)
            && finite_rect(frames.minimize)
            && finite_rect(frames.zoom))
        .then_some(frames)
    }

    fn native_window(&self) -> &NSWindow {
        // SAFETY: `MacWindow::open` initializes this pointer with an `NSWindow` or `NSPanel` instance.
        // Both types can be borrowed as `NSWindow`.
        unsafe { &*self.native_window.cast::<NSWindow>() }
    }

    fn traffic_light_buttons(&self) -> Option<TrafficLightButtons> {
        Self::buttons_of(self.native_window())
    }

    fn buttons_of(window: &NSWindow) -> Option<TrafficLightButtons> {
        Some(TrafficLightButtons {
            close: window.standardWindowButton(NSWindowButton::CloseButton)?,
            minimize: window.standardWindowButton(NSWindowButton::MiniaturizeButton)?,
            zoom: window.standardWindowButton(NSWindowButton::ZoomButton)?,
        })
    }

    fn titlebar_container(close_button: &NSButton) -> Option<Retained<NSView>> {
        // SAFETY: `close_button` comes from AppKit's `standardWindowButton(_:)`.
        // Although `superview` is unsafe, objc2 returns each result as `Retained<NSView>`.
        unsafe {
            let button_container = close_button.superview()?;
            button_container.superview()
        }
    }

    fn restore_traffic_light(&mut self) {
        if self.holds_traffic_lights_for_sheet() {
            return;
        }
        if let Some(frames) = self.traffic_light_frames.take() {
            Self::restore_traffic_light_frames(self.native_window(), frames);
        }
    }

    fn schedule_host_button_restore(&mut self) {
        let Some(frames) = self.traffic_light_frames.take() else {
            return;
        };
        let window = self.native_window().retain();
        let host = Retained::as_ptr(&window) as usize;
        let token = hold_host_restore(host, frames);
        let background = self.background_executor.clone();
        self.foreground_executor
            .spawn(async move {
                layout_writes::after_callbacks().await;
                while holds_host_restore(host, token) && sheet_holds_theme_widgets(&window) {
                    background.timer(SHEET_END_POLL).await;
                    layout_writes::after_callbacks().await;
                }
                if let Some(frames) = take_host_restore(host, Some(token)) {
                    Self::restore_traffic_light_frames(&window, frames);
                }
            })
            .detach();
    }

    fn restore_traffic_light_frames(window: &NSWindow, frames: TrafficLightFrames) {
        if !finite_rect(frames.titlebar)
            || !finite_rect(frames.close)
            || !finite_rect(frames.minimize)
            || !finite_rect(frames.zoom)
        {
            return;
        }
        let Some(buttons) = Self::buttons_of(window) else {
            return;
        };
        let Some(titlebar_container) = Self::titlebar_container(&buttons.close) else {
            return;
        };

        if buttons.close.frame() != frames.close {
            layout_writes::record_in_window(Writer::TrafficLights, window);
            buttons.close.setFrame(frames.close);
            buttons.close.updateTrackingAreas();
        }
        if buttons.minimize.frame() != frames.minimize {
            layout_writes::record_in_window(Writer::TrafficLights, window);
            buttons.minimize.setFrame(frames.minimize);
            buttons.minimize.updateTrackingAreas();
        }
        if buttons.zoom.frame() != frames.zoom {
            layout_writes::record_in_window(Writer::TrafficLights, window);
            buttons.zoom.setFrame(frames.zoom);
            buttons.zoom.updateTrackingAreas();
        }
        if titlebar_container.frame() != frames.titlebar {
            layout_writes::record_in_window(Writer::TrafficLights, window);
            titlebar_container.setFrame(frames.titlebar);
            titlebar_container.updateTrackingAreas();
        }
    }

    pub(crate) fn start_display_link(&mut self, window_state: &Rc<Mutex<MacWindowState>>) {
        self.stop_display_link();
        if self.presents_directly() {
            if self.frame_demand.pending() {
                self.request_direct_frame(window_state);
            }
            return;
        }
        self.attach_display_link(window_state);
        schedule_link_detach(self, window_state);
    }

    fn presents_directly(&self) -> bool {
        matches!(self.frame_source, FrameSource::Metal(_)) && !self.present_mode.wants_link()
    }

    fn request_direct_frame(&mut self, window_state: &Rc<Mutex<MacWindowState>>) {
        if self.closed.load(Ordering::Acquire) || !self.is_occlusion_visible() {
            return;
        }
        if self.commit_request.display() {
            schedule_commit_display(window_state);
        }
    }

    fn escalate_to_display_link(&mut self, window_state: &Rc<Mutex<MacWindowState>>) {
        let attached = matches!(
            &self.frame_source,
            FrameSource::Metal(frames) if frames.is_attached()
        );
        if !attached {
            self.attach_display_link(window_state);
        }
        schedule_link_detach(self, window_state);
    }

    fn attach_display_link(&mut self, window_state: &Rc<Mutex<MacWindowState>>) {
        if self.closed.load(Ordering::Acquire) || !self.is_occlusion_visible() {
            return;
        }
        #[cfg(feature = "test-support")]
        if self.refuses_display_links {
            return;
        }
        let screen: *mut AnyObject = unsafe { msg_send![self.native_window, screen] };
        let Some(display_id) = display_id_for_screen(screen) else {
            return;
        };
        let interval = self.cached_refresh_interval();
        match &mut self.frame_source {
            FrameSource::Metal(metal_frames) => {
                let Some(layer) = self.renderer.layer() else {
                    return;
                };
                let main_thread =
                    crate::main_thread_marker().expect("macOS windows require the main thread");
                let window_state = Rc::downgrade(window_state);
                let source = MetalFrameSource::new(layer, main_thread, interval, move |update| {
                    if let Some(window_state) = window_state.upgrade() {
                        metal_frame(&window_state, update);
                    }
                });
                if let Some(source) = source {
                    metal_frames.abandon_gesture_mode();
                    self.renderer.set_presents_with_transaction(false);
                    metal_frames.replace(Some(source));
                    self.renderer.set_display_link_attached(true);
                }
            }
            FrameSource::DisplayLink(frame_source) => {
                let data = self.native_view.as_ptr() as *mut c_void;
                frame_source
                    .get_or_insert_with(|| WindowFrameSource::new(data, step))
                    .start(display_id, self.frame_demand.pending())
                    .log_err();
            }
        }
    }

    fn is_occlusion_visible(&self) -> bool {
        counts_as_occlusion_visible(
            self.native_window()
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible),
            self.films_while_hidden,
        )
    }

    fn park_drawables(&mut self) {
        self.idle_park_task.take();
        drawable_parking::park_layer(
            &mut self.drawable_parking,
            &mut self.renderer,
            &self.instance_buffer_pool,
        );
        if self.drawable_parking.is_parked() {
            self.deferred_presents.invalidate_geometry();
            self.composited_groups.park_drawables();
        }
    }

    fn park_idle_drawables(&mut self) {
        if drawable_parking::park_layer_idle(
            &mut self.drawable_parking,
            &mut self.renderer,
            &self.instance_buffer_pool,
        ) {
            self.composited_groups.park_drawables();
        }
    }

    fn unpark_drawables(&mut self) -> bool {
        drawable_parking::unpark_layer(&mut self.drawable_parking, &mut self.renderer)
    }

    fn current_drawable_size(
        &self,
        drawable: &objc2::runtime::ProtocolObject<dyn objc2_quartz_core::CAMetalDrawable>,
    ) -> Option<Size<DevicePixels>> {
        let texture = objc2_quartz_core::CAMetalDrawable::texture(drawable);
        let drawable_size = size(
            DevicePixels(objc2_metal::MTLTexture::width(&*texture) as i32),
            DevicePixels(objc2_metal::MTLTexture::height(&*texture) as i32),
        );
        if !self.drawable_parking.is_parked()
            && self
                .pending_drawable_size
                .is_some_and(|expected| !first_frame::drawable_fits(drawable_size, expected))
        {
            return None;
        }
        Some(drawable_size)
    }

    fn update_can_draw(
        &mut self,
        drawable: &objc2::runtime::ProtocolObject<dyn objc2_quartz_core::CAMetalDrawable>,
    ) -> bool {
        let Some(drawable_size) = self.current_drawable_size(drawable) else {
            return false;
        };
        drawable_parking::update_can_draw(
            &mut self.drawable_parking,
            &mut self.renderer,
            drawable_size,
        )
    }

    pub(super) fn can_draw_acquired(
        &mut self,
        drawable: &objc2::runtime::ProtocolObject<dyn objc2_quartz_core::CAMetalDrawable>,
    ) -> bool {
        if self.keeps_drawables_parked() {
            return false;
        }
        let Some(drawable_size) = self.current_drawable_size(drawable) else {
            return false;
        };
        drawable_parking::acquired_can_draw(
            &mut self.drawable_parking,
            &mut self.renderer,
            drawable_size,
        )
    }

    fn note_frame_activity(&mut self) {
        self.last_frame_at = std::time::Instant::now();
        if self.drawable_parking.is_idle_parked() {
            self.unpark_drawables();
        }
    }

    fn stop_deferred_presents(&mut self) {
        self.idle_park_task.take();
        self.renderer.set_deferred_present_ready(None);
        self.deferred_presents.clear();
        drop(self.deferred_present_delivery.take());
    }

    fn keeps_drawables_parked(&mut self) -> bool {
        self.last_frame_at = std::time::Instant::now();
        if !self.drawable_parking.is_occlusion_parked() {
            if self.drawable_parking.is_idle_parked() {
                self.unpark_drawables();
            }
            return false;
        }
        if self.is_occlusion_visible() {
            self.unpark_drawables();
            return false;
        }
        true
    }

    fn set_drawable_size(&mut self, drawable_size: Size<DevicePixels>) {
        let drawable_size = self
            .zoom_drawable_size
            .map_or(drawable_size, |zoom| zoom.max(&drawable_size));
        self.pending_drawable_size = Some(drawable_size);
        if let Some(glass) = &mut self.liquid_glass {
            glass.invalidate_frames();
        }
        if let Some(effects) = &mut self.visual_effects {
            effects.invalidate_frames();
        }
        self.deferred_presents.invalidate_geometry();
        if let Some(drawable_size) = self.drawable_parking.resize(drawable_size)
            && (self.zoom_drawable_size.is_none()
                || drawable_parking::layer_drawable_size(&self.renderer) != Some(drawable_size))
        {
            self.renderer.update_drawable_size(drawable_size);
        }
    }

    pub(crate) fn exit_gesture_mode(&mut self) {
        if let FrameSource::Metal(metal_frames) = &self.frame_source
            && metal_frames.is_in_gesture_mode()
        {
            metal_frames.abandon_gesture_mode();
            self.renderer.set_presents_with_transaction(false);
        }
    }

    fn cancel_pending_material_motion(&mut self) {
        let canceled_material_motion = std::mem::take(&mut self.pending_material_motion);
        if canceled_material_motion
            && !matches!(
                &self.frame_source,
                FrameSource::Metal(frames) if frames.is_in_gesture_mode()
            )
        {
            self.renderer.set_presents_with_transaction(false);
        }
    }

    pub(crate) fn stop_display_link(&mut self) {
        self.cancel_pending_material_motion();
        match &mut self.frame_source {
            FrameSource::Metal(metal_frames) => {
                if metal_frames.is_attached() {
                    // Detach the link rather than pause it, so that a synchronous
                    // draw can use the layer's `nextDrawable`.
                    metal_frames.replace(None);
                    self.renderer.set_display_link_attached(false);
                }
            }
            FrameSource::DisplayLink(Some(frame_source)) => frame_source.stop(),
            FrameSource::DisplayLink(None) => {}
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.native_window()
            .styleMask()
            .contains(NSWindowStyleMask::FullScreen)
    }

    fn uses_fullscreen_backdrop(&self) -> bool {
        self.is_entering_fullscreen || self.is_exiting_fullscreen || self.is_fullscreen()
    }

    fn toggle_simple_fullscreen(&mut self) -> Option<SimpleFullscreenPlan> {
        // If the window is in native fullscreen, simple fullscreen would conflict
        // with AppKit's own fullscreen handling, so ignore the request.
        if self.is_fullscreen() {
            return None;
        }

        if let Some(saved) = self.simple_fullscreen_state.take() {
            Some(SimpleFullscreenPlan::Exit(saved))
        } else {
            let screen = self.native_window().screen()?;
            let screen_frame = screen.frame();
            let bounds = self.bounds();

            self.simple_fullscreen_state = Some(SimpleFullscreenState {
                frame: self.native_window().frame(),
                bounds,
                style_mask: self.native_window().styleMask(),
            });

            Some(SimpleFullscreenPlan::Enter { screen_frame })
        }
    }

    fn bounds(&self) -> Bounds<Pixels> {
        let generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        if let Some((cached_gen, bounds)) = self.cached_bounds.get()
            && cached_gen == generation
        {
            return bounds;
        }
        let mut window_frame = self.native_window().frame();
        let Some(screen) = self.native_window().screen() else {
            return Bounds::new(point(px(0.), px(0.)), gpui::DEFAULT_WINDOW_SIZE);
        };
        let screen_frame = screen.frame();

        window_frame.origin.y =
            screen_frame.size.height - window_frame.origin.y - window_frame.size.height;

        let bounds = Bounds::new(
            point(
                px((window_frame.origin.x - screen_frame.origin.x) as f32),
                px((window_frame.origin.y + screen_frame.origin.y) as f32),
            ),
            size(
                px(window_frame.size.width as f32),
                px(window_frame.size.height as f32),
            ),
        );
        self.cached_bounds.set(Some((generation, bounds)));
        bounds
    }

    pub(crate) fn content_size(&self) -> Size<Pixels> {
        if let Some(content_size) = self.cached_content_size.get() {
            return content_size;
        }
        let NSSize { width, height } = self
            .host_view()
            .or_else(|| self.native_window().contentView())
            .map_or_default(|view| view.frame().size);
        let content_size = size(px(width as f32), px(height as f32));
        self.cached_content_size.set(Some(content_size));
        content_size
    }

    pub(crate) fn scale_factor(&self) -> f32 {
        let generation = DISPLAY_GENERATION.load(Ordering::Acquire);
        if let Some((cached_gen, scale_factor)) = self.cached_scale_factor.get()
            && cached_gen == generation
        {
            return scale_factor;
        }
        let scale_factor = get_scale_factor(self.native_window);
        self.cached_scale_factor
            .set(Some((generation, scale_factor)));
        scale_factor
    }

    fn window_bounds(&self) -> WindowBounds {
        if self.is_fullscreen() {
            WindowBounds::Fullscreen(self.fullscreen_restore_bounds)
        } else if let Some(state) = &self.simple_fullscreen_state {
            WindowBounds::Windowed(state.bounds)
        } else {
            WindowBounds::Windowed(self.bounds())
        }
    }
}

pub(crate) struct MacWindow(pub(crate) Rc<Mutex<MacWindowState>>, MainThreadMarker);

fn wake_frame(window_state: &Rc<Mutex<MacWindowState>>) {
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) {
        return;
    }
    lock.note_frame_activity();
    let state = &mut *lock;
    match &mut state.frame_source {
        FrameSource::Metal(frames) => {
            let frames = frames.clone();
            let in_frame = state.in_frame_callback;
            let dispatching_movement = state.dispatching_movement;
            let route = (state.present_mode.is_direct()
                && !in_frame
                && !state.in_commit_frame
                && !frames.is_in_gesture_mode())
            .then(|| {
                if state.pending_material_motion || dispatching_movement {
                    present_mode::FrameRoute::Direct
                } else {
                    state.present_mode.on_wake(std::time::Instant::now())
                }
            });
            drop(lock);
            frames.wake();
            if !in_frame && !dispatching_movement && frames.is_in_gesture_mode() {
                gesture_present::schedule_tick(window_state, &frames);
            }
            let Some(route) = route else {
                return;
            };
            let mut lock = window_state.lock();
            if route == present_mode::FrameRoute::Direct && !frames.is_attached() {
                lock.request_direct_frame(window_state);
            } else {
                lock.escalate_to_display_link(window_state);
            }
        }
        FrameSource::DisplayLink(source) => {
            state.frame_demand.request();
            if let Some(source) = source {
                source.wake().log_err();
            }
        }
    }
}

impl MacWindow {
    pub fn open(
        handle: AnyWindowHandle,
        WindowParams {
            bounds,
            titlebar,
            kind,
            is_movable,
            app_owns_titlebar_drag,
            is_resizable,
            is_minimizable,
            focus,
            show,
            display_id,
            window_min_size,
            tabbing_identifier,
            use_display_p3,
            deep_color,
            host_window,
            ..
        }: WindowParams,
        cursor_visible: Arc<AtomicBool>,
        foreground_executor: ForegroundExecutor,
        background_executor: BackgroundExecutor,
        renderer_context: renderer::Context,
        marker: MainThreadMarker,
    ) -> Result<Self> {
        ensure_classes();
        let (focus, show, fast_popup) = crate::fast::anchored_popup::prepare(&kind, focus, show);
        let fast_renderer_context = renderer_context.clone();
        autoreleasepool(|_| unsafe {
            if let Some(host) = host_window {
                hosted::prepare(host.window_ptr().cast())?;
            }
            let renderer = renderer::new_renderer(
                renderer_context.clone(),
                false,
                use_display_p3,
                deep_color,
            )?;
            let allows_automatic_window_tabbing =
                host_window.is_none() && tabbing_identifier.is_some();
            if host_window.is_none() {
                let () = msg_send![
                    class!(NSWindow),
                    setAllowsAutomaticWindowTabbing: allows_automatic_window_tabbing.to_objc()
                ];
            }

            let mut style_mask;
            if let Some(titlebar) = titlebar.as_ref() {
                style_mask = NSWindowStyleMask::Closable | NSWindowStyleMask::Titled;

                if is_resizable {
                    style_mask |= NSWindowStyleMask::Resizable;
                }

                if is_minimizable {
                    style_mask |= NSWindowStyleMask::Miniaturizable;
                }

                if titlebar.appears_transparent {
                    style_mask |= NSWindowStyleMask::FullSizeContentView;
                }
            } else {
                style_mask = NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView;
            }

            let window_class = match kind {
                WindowKind::Normal => WINDOW_CLASS,
                WindowKind::AnchoredPopup(ref fast_options) => {
                    crate::fast::anchored_popup::panel_class(fast_options, &mut style_mask)
                }
                WindowKind::PopUp => {
                    style_mask |= NSWindowStyleMask::NonactivatingPanel;
                    PANEL_CLASS
                }
                WindowKind::Floating | WindowKind::Dialog => PANEL_CLASS,
            };

            let display = display_id
                .and_then(MacDisplay::find_by_id)
                .unwrap_or_else(MacDisplay::primary);

            let mut target_screen = None;
            let screens = NSScreen::screens(marker);
            for screen in screens.iter() {
                if display_id_for_screen(Retained::as_ptr(&screen).cast_mut().cast())
                    == Some(display.0)
                {
                    target_screen = Some(screen);
                    break;
                }
            }
            let matched_target_screen = target_screen.is_some();
            let target_screen = target_screen.or_else(|| NSScreen::mainScreen(marker));
            let screen_frame = target_screen
                .as_ref()
                .map_or_default(|screen| screen.frame());
            let display_height = if matched_target_screen {
                screen_frame.size.height
            } else {
                display.bounds().size.height.as_f32() as f64
            };

            let window_rect = NSRect::new(
                NSPoint::new(
                    screen_frame.origin.x + bounds.origin.x.as_f32() as f64,
                    screen_frame.origin.y + (display_height - bounds.origin.y.as_f32() as f64),
                ),
                NSSize::new(
                    bounds.size.width.as_f32() as f64,
                    bounds.size.height.as_f32() as f64,
                ),
            );

            let native_window: *mut AnyObject = match host_window {
                Some(host) => host.window_ptr().cast(),
                None => {
                    let native_window: *mut AnyObject = msg_send![window_class, alloc];
                    let native_window: *mut AnyObject = msg_send![
                        native_window,
                        initWithContentRect: window_rect,
                        styleMask: style_mask,
                        backing: NSBackingStoreType::Buffered,
                        defer: Bool::NO,
                        screen: target_screen.as_deref()
                    ];
                    assert!(!native_window.is_null());
                    let () = msg_send![
                        native_window,
                        registerForDraggedTypes: &*external_drop::dragged_types()
                    ];
                    let () = msg_send![
                        native_window,
                        setReleasedWhenClosed: Bool::NO
                    ];
                    native_window
                }
            };

            let content_view: *mut AnyObject =
                match host_window.and_then(|host| host.host_view_ptr()) {
                    Some(host_view) => host_view.cast(),
                    None => msg_send![native_window, contentView],
                };
            let native_view: *mut AnyObject = msg_send![VIEW_CLASS, alloc];
            let content_bounds: NSRect = msg_send![content_view, bounds];
            let native_view: *mut AnyObject = msg_send![native_view, initWithFrame: content_bounds];
            assert!(!native_view.is_null());

            let films_while_hidden = gpui::frame_tap::films_hidden_windows();
            let metal_frames =
                paces_with_metal_frames(MetalFrameSource::is_available(), films_while_hidden)
                    .then(|| Rc::new(MetalFrames::from_env()));
            let drawable_parking =
                drawable_parking::DrawableParking::from_env().sharing(&renderer_context);
            let state = Rc::new(Mutex::new(MacWindowState {
                handle,
                foreground_executor,
                background_executor,
                native_window,
                native_view: NonNull::new_unchecked(native_view),
                fast_composition: crate::fast::composition::MacComposition::new(
                    fast_renderer_context,
                ),
                blurred_view: None,
                background_appearance: WindowBackgroundAppearance::Opaque,
                cursor_style: CursorStyle::Arrow,
                cursor_visible,
                frame_demand: metal_frames
                    .as_ref()
                    .map(|frames| frames.demand.clone())
                    .unwrap_or_else(|| {
                        Rc::new(crate::display_link::FrameDemand::for_capture(true))
                    }),
                frame_source: match &metal_frames {
                    Some(metal_frames) => FrameSource::Metal(metal_frames.clone()),
                    None => FrameSource::DisplayLink(None),
                },
                renderer,
                instance_buffer_pool: renderer_context,
                drawable_parking,
                drawable_acquisition: frame_drawable::Acquisition::default(),
                idle_park_task: None,
                present_mode: present_mode::PresentMode::default(),
                link_detach_task: None,
                last_frame_at: std::time::Instant::now(),
                first_frame: first_frame::FirstFrame::from_env(),
                request_frame_callback: None,
                in_frame_callback: false,
                in_commit_frame: false,
                in_link_step: false,
                commit_frame_drew: false,
                dispatching_movement: false,
                pending_material_motion: false,
                frame_drawable_discarded: false,
                last_present_deferred: false,
                commit_request: commit_request::CommitRequest::default(),
                input_latency_callback: None,
                input_latency_delivery: None,
                fetch_service: fetch_service::FetchService::default(),
                fetch_landed: None,
                event_callback: None,
                activate_callback: None,
                idle_park_callback: None,
                visibility_callback: None,
                last_visibility: None,
                resize_callback: None,
                moved_callback: None,
                display_changed_callback: None,
                should_close_callback: None,
                close_callback: None,
                appearance_changed_callback: None,
                input_handler: None,
                last_key_equivalent: None,
                last_left_mouse_down_event: None,
                handed_window_move: None,
                window_move_serial: 0,
                synthetic_drag_counter: 0,
                traffic_light_position: titlebar
                    .as_ref()
                    .and_then(|titlebar| titlebar.traffic_light_position),
                native_titlebar_visible: true,
                traffic_light_frames: None,
                traffic_lights_await_sheet_end: false,
                pending_titlebar_visibility: false,
                pre_fullscreen_traffic_light_frames: None,
                transparent_titlebar: host_window.is_none()
                    && titlebar
                        .as_ref()
                        .is_none_or(|titlebar| titlebar.appears_transparent),
                previous_modifiers_changed_event: None,
                keystroke_for_do_command: DoCommandKeystroke::Idle,
                do_command_handled: None,
                external_files_dragged: false,
                first_mouse: false,
                app_owns_titlebar_drag,
                fullscreen_restore_bounds: Bounds::default(),
                is_entering_fullscreen: false,
                is_exiting_fullscreen: false,
                simple_fullscreen_state: None,
                move_tab_to_new_window_callback: None,
                merge_all_windows_callback: None,
                select_next_tab_callback: None,
                select_previous_tab_callback: None,
                toggle_tab_bar_callback: None,
                activated_least_once: false,
                closed: Arc::new(AtomicBool::new(false)),
                pending_resize: false,
                pending_move: false,
                pending_appearance_change: false,
                delivered_appearance: None,
                pending_traffic_light_layout: false,
                traffic_light_alpha: 1.0,
                sharing_indicator_hidden_by_us: false,
                title_generation: 0,
                edited_generation: 0,
                document_path_generation: 0,
                accesskit_adapter: None,
                pending_a11y_updates: VecDeque::new(),
                pending_a11y_focus: None,
                sheet_parent: None,
                native_views: native_views::NativeViews::default(),
                backdrop: None,
                backdrop_spec: None,
                backdrop_gradients: gpui::BackdropGradients::default(),
                liquid_glass: Some(liquid_glass::GlassHost::default()),
                visual_effects: Some(visual_effect::EffectHost::default()),
                effect_backings_stale: false,
                composited_groups: composited_groups::CompositedHost::default(),
                host: None,
                material_change_presents: 0,
                traffic_light_requests: traffic_lights::TrafficLightRequests::default(),
                traffic_light_watch: None,
                state_handle: Weak::new(),
                films_while_hidden,
                #[cfg(feature = "test-support")]
                refuses_display_links: false,
                #[cfg(feature = "test-support")]
                frame_fallback_off: false,
                #[cfg(feature = "test-support")]
                frame_fallback_served: 0,
                unpresented_frames: 0,
                unavailable_drawables: 0,
                layouts_held_for_present: 0,
                pending_drawable_size: None,
                zoom_drawable_size: None,
                link_frames_deferred_for_groups: 0,
                stall_recoveries: 0,
                stalled_with: gpui::StallFlags::default(),
                debug_stall: debug_stall::DebugStall::from_env(),
                deferred_presents: Default::default(),
                deferred_present_delivery: None,
                cached_view_frame: Cell::new(None),
                cached_content_size: Cell::new(None),
                cached_bounds: Cell::new(None),
                cached_scale_factor: Cell::new(None),
                cached_display_id: Cell::new(None),
                cached_refresh_interval: Cell::new(None),
                cached_appearance: Cell::new(None),
                cached_is_active: Cell::new(None),
            }));
            state.lock().state_handle = Rc::downgrade(&state);
            {
                let landed = fetch_landing::FetchLanded::new(Rc::downgrade(&state));
                let mut lock = state.lock();
                lock.drawable_acquisition.notify_landings(landed.notifier());
                lock.fetch_landed = Some(landed);
            }
            let mut window = Self(state, marker);
            {
                let delivery =
                    deferred_presents::DeferredPresentDelivery::new(Rc::downgrade(&window.0));
                let mut lock = window.0.lock();
                lock.renderer
                    .set_deferred_present_ready(Some(delivery.ready()));
                lock.deferred_present_delivery = Some(delivery);
            }

            if host_window.is_some() {
                let host = hosted::Host::attach(&window.0, native_window, native_view);
                let mut lock = window.0.lock();
                lock.host = Some(host);
                if let Some(frames) = take_host_restore(native_window as usize, None) {
                    lock.traffic_light_frames = Some(frames);
                }
                drop(lock);
                let () = msg_send![
                    native_view,
                    registerForDraggedTypes: &*external_drop::dragged_types()
                ];
            } else {
                (*native_window)
                    .class()
                    .instance_variable(WINDOW_STATE_IVAR)
                    .expect("GPUI window state ivar")
                    .load_ptr::<*mut c_void>(&*native_window)
                    .write(Rc::into_raw(window.0.clone()).cast_mut().cast());
                let _: () = msg_send![native_window, setDelegate: native_window];
            }
            (*native_view)
                .class()
                .instance_variable(WINDOW_STATE_IVAR)
                .expect("GPUI view state ivar")
                .load_ptr::<*mut c_void>(&*native_view)
                .write(Rc::into_raw(window.0.clone()).cast_mut().cast());

            if host_window.is_none() {
                if let Some(title) = titlebar
                    .as_ref()
                    .and_then(|t| t.title.as_ref().map(AsRef::as_ref))
                {
                    window.set_title(title);
                }

                let _: () = msg_send![native_window, setMovable: is_movable.to_objc()];

                if let Some(window_min_size) = window_min_size {
                    let _: () = msg_send![native_window, setContentMinSize: NSSize {
                        width: window_min_size.width.to_f64(),
                        height: window_min_size.height.to_f64(),
                    }];
                }

                if titlebar.is_none_or(|titlebar| titlebar.appears_transparent) {
                    let _: () = msg_send![native_window, setTitlebarAppearsTransparent: Bool::YES];
                    let _: () = msg_send![
                        native_window,
                        setTitleVisibility: NSWindowTitleVisibility::Hidden
                    ];
                }
            }

            let _: () = msg_send![native_view, setAutoresizingMask: NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable];
            let _: () = msg_send![native_view, setWantsBestResolutionOpenGLSurface: Bool::YES];

            // From winit crate: On Mojave, views automatically become layer-backed shortly after
            // being added to a native_window. Changing the layer-backedness of a view breaks the
            // association between the view and its associated OpenGL context. To work around this,
            // on we explicitly make the view layer-backed up front so that AppKit doesn't do it
            // itself and break the association with its context.
            let _: () = msg_send![native_view, setWantsLayer: Bool::YES];
            let _: () = msg_send![native_view, setLayerContentsPlacement: NSViewLayerContentsPlacement::TopLeft];
            let _: () = msg_send![
            native_view,
            setLayerContentsRedrawPolicy: NSViewLayerContentsRedrawPolicy::DuringViewResize
            ];

            let native_view: *mut AnyObject = msg_send![native_view, autorelease];
            let _: () = msg_send![content_view, addSubview: native_view];
            if host_window.is_none() || focus {
                let _: Bool = msg_send![native_window, makeFirstResponder: native_view];
            }

            let main_window: *mut AnyObject =
                if kind == WindowKind::Dialog || allows_automatic_window_tabbing {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    msg_send![app, mainWindow]
                } else {
                    ptr::null_mut()
                };
            let mut sheet_parent = None;

            // SAFETY: This is the live GPUIView (an NSView subclass) added to the
            // content view above, and window creation runs on the main thread.
            let tracking_view = &*native_view.cast::<NSView>();

            match kind {
                _ if host_window.is_some() => add_mouse_tracking_area(tracking_view),
                WindowKind::Normal | WindowKind::Floating => {
                    if kind == WindowKind::Floating {
                        // Let the window float keep above normal windows.
                        let _: () = msg_send![native_window, setLevel: NSFloatingWindowLevel];
                        let _: () = msg_send![native_window, setAcceptsMouseMovedEvents: Bool::YES];
                    } else {
                        let _: () = msg_send![native_window, setLevel: NSNormalWindowLevel];
                        let _: () = msg_send![native_window, setAcceptsMouseMovedEvents: Bool::NO];
                        add_mouse_tracking_area(tracking_view);
                    }

                    if let Some(tabbing_identifier) = tabbing_identifier {
                        let tabbing_id = ns_string(tabbing_identifier.as_str());
                        let _: () = msg_send![native_window, setTabbingIdentifier: tabbing_id];
                    } else {
                        let _: () = msg_send![native_window, setTabbingIdentifier:ptr::null_mut::<AnyObject>()];
                    }
                }
                WindowKind::PopUp | WindowKind::AnchoredPopup(_) => {
                    add_mouse_tracking_area(tracking_view);

                    let _: () = msg_send![native_window, setLevel: NSPopUpWindowLevel];
                    let _: () = msg_send![
                        native_window,
                        setAnimationBehavior: NSWindowAnimationBehavior::UtilityWindow
                    ];
                    let _: () = msg_send![native_window, setCollectionBehavior: NSWindowCollectionBehavior::CanJoinAllSpaces
                            | NSWindowCollectionBehavior::FullScreenAuxiliary];
                }
                WindowKind::Dialog => {
                    if !main_window.is_null() {
                        let parent = {
                            let active_sheet: *mut AnyObject =
                                msg_send![main_window, attachedSheet];
                            if active_sheet.is_null() {
                                main_window
                            } else {
                                active_sheet
                            }
                        };
                        let _: () = msg_send![parent, beginSheet: native_window, completionHandler: None::<&block2::Block<dyn Fn(NSInteger)>>];
                        sheet_parent = Some(parent);
                    }
                }
            }

            if allows_automatic_window_tabbing
                && !main_window.is_null()
                && main_window != native_window
            {
                let main_window_is_fullscreen = (&*main_window.cast::<NSWindow>())
                    .styleMask()
                    .contains(NSWindowStyleMask::FullScreen);
                let user_tabbing_preference = Self::get_user_tabbing_preference()
                    .unwrap_or(UserTabbingPreference::InFullScreen);
                let should_add_as_tab = user_tabbing_preference == UserTabbingPreference::Always
                    || user_tabbing_preference == UserTabbingPreference::InFullScreen
                        && main_window_is_fullscreen;

                if should_add_as_tab {
                    let main_window_can_tab: Bool =
                        msg_send![main_window, respondsToSelector: sel!(addTabbedWindow:ordered:)];
                    let main_window_visible: Bool = msg_send![main_window, isVisible];

                    if main_window_can_tab == Bool::YES && main_window_visible == Bool::YES {
                        let _: () = msg_send![main_window, addTabbedWindow: native_window, ordered: NSWindowOrderingMode::Above];

                        // Ensure the window is visible immediately after adding the tab, since the tab bar is updated with a new entry at this point.
                        // Note: Calling orderFront here can break fullscreen mode (makes fullscreen windows exit fullscreen), so only do this if the main window is not fullscreen.
                        if !main_window_is_fullscreen {
                            let _: () =
                                msg_send![native_window, orderFront: ptr::null_mut::<AnyObject>()];
                        }
                    }
                }
            }

            if host_window.is_none() {
                let _: () = msg_send![native_window, setFrameTopLeftPoint: window_rect.origin];
            }

            if focus && show && host_window.is_none() {
                let _: () =
                    msg_send![native_window, makeKeyAndOrderFront: ptr::null_mut::<AnyObject>()];
            } else if show && host_window.is_none() {
                let _: () = msg_send![native_window, orderFront: ptr::null_mut::<AnyObject>()];
            }

            {
                let mut window_state = window.0.lock();
                window_state.move_traffic_light();
                window_state.sheet_parent = sheet_parent;
            }

            crate::fast::anchored_popup::attach(window, fast_popup)
        })
    }

    fn place_native_views_unseen(
        &self,
        mut this: parking_lot::MutexGuard<'_, MacWindowState>,
        scene: &gpui::Scene,
    ) {
        let places_every_view = this.deferred_presents.holds_layouts();
        let native_view_layout = native_views::plan_layout(&this, scene, places_every_view, &[]);
        let native_view_layout = this.deferred_presents.supersede_all(native_view_layout);
        native_views::update_background(&mut this, scene);
        native_views::scene_drawn(&mut this, scene);
        drop(this);
        native_views::apply_layout(&self.0, native_view_layout);
    }

    fn draw_scene(&self, scene: &gpui::Scene, presentation: first_frame::Presentation) -> bool {
        if layout_writes::in_layout_or_display_callback() {
            self.draw_with_next_commit();
            return false;
        }
        let mut this = self.0.lock();
        if this.keeps_drawables_parked() {
            this.unpresented_frames = 0;
            self.place_native_views_unseen(this, scene);
            return false;
        }
        if this.debug_stall.refuses_present() {
            this.frame_drawable_discarded |= this.in_frame_callback;
            this.unpresented_frames = this.unpresented_frames.saturating_add(1);
            return false;
        }
        let groups = scene.composited_groups();
        let needs_full_layout =
            this.pending_drawable_size.is_some() || this.deferred_presents.holds_layouts();
        let mut native_view_layout =
            native_views::plan_layout(&this, scene, needs_full_layout, &groups);
        let shown = this.traffic_light_position;
        let alpha = this.traffic_light_alpha;
        native_view_layout.set_traffic_light(this.traffic_light_requests.for_scene(
            scene.traffic_lights,
            shown,
            alpha,
            needs_full_layout,
        ));
        if scene.traffic_lights.is_some() && native_view_layout.traffic_light.is_none() {
            this.sync_sharing_indicator();
        }
        let material_changes = needs_full_layout
            || native_view_layout.changes_shown_materials(&this)
            || this.native_window().inLiveResize();
        let metal_frames = match &this.frame_source {
            FrameSource::Metal(metal_frames) => Some(metal_frames.clone()),
            FrameSource::DisplayLink(_) => None,
        };
        let link_callback = this.in_frame_callback
            && metal_frames
                .as_ref()
                .is_some_and(|frames| frames.is_attached());
        let supports_gesture_present = metal_frames
            .as_ref()
            .is_some_and(|frames| frames.supports_gesture_present());
        let chrome_transaction = material_changes
            && presentation == first_frame::Presentation::Normal
            && (!link_callback || this.deferred_present_delivery.is_some())
            && (scene.traffic_lights.is_some()
                || native_view_layout.changes_composited_groups(&this)
                || (link_callback && !supports_gesture_present));
        this.renderer.set_chrome_transaction(chrome_transaction);
        if this.in_commit_frame
            && !material_changes
            && presentation == first_frame::Presentation::Normal
            && this.renderer.presents_with_transaction()
        {
            this.renderer.set_presents_with_transaction(false);
        }
        if material_changes
            && let Some(metal_frames) = &metal_frames
            && metal_frames.is_in_gesture_mode()
        {
            metal_frames.note_material_motion();
        }
        let presents_material_changes = presentation == first_frame::Presentation::Normal
            && !this.renderer.presents_with_transaction()
            && material_changes
            && !(link_callback && this.renderer.uses_chrome_surfaces());
        let onset = presents_material_changes && this.in_frame_callback;
        let mut restart_link = false;
        if presents_material_changes {
            if onset && !supports_gesture_present {
                this.renderer.set_frame_drawable(None);
                this.frame_drawable_discarded = true;
                this.unpresented_frames = this.unpresented_frames.saturating_add(1);
                return false;
            }
            if !onset && this.renderer.is_display_link_attached() {
                this.renderer.set_frame_drawable(None);
                this.stop_display_link();
                restart_link = true;
            }
            this.pending_material_motion = onset;
            this.renderer.set_presents_with_transaction(true);
        }
        drop(this);
        let drawable = self.usable_drawable(frame_drawable::next_drawable(&self.0));
        let composited = if onset && !chrome_transaction {
            composited_groups::Prepared::none()
        } else {
            self.prepare_composited(&groups, &drawable)
        };
        let mut this = self.0.lock();
        if composited.groups.len() < groups.len()
            && this.in_frame_callback
            && this.unpresented_frames < PRESENT_RETRIES
            && !this.renderer.records_frames()
            && let Some(size) = this.renderer.supplied_drawable_size()
            && composited.missing_visible_glass(&groups, size)
        {
            this.renderer.set_frame_drawable(None);
            this.frame_drawable_discarded = true;
            this.unpresented_frames += 1;
            return false;
        }
        let draws_into_link_drawable =
            link_callback && matches!(drawable, frame_drawable::FrameDrawable::Supplied);
        if draws_into_link_drawable
            && !this.renderer.uses_chrome_surfaces()
            && composited_groups::moves_groups(
                &this.composited_groups.placed_keys(),
                &composited.groups,
            )
        {
            this.renderer.set_frame_drawable(None);
            this.frame_drawable_discarded = true;
            this.pending_material_motion = supports_gesture_present;
            this.unpresented_frames = this.unpresented_frames.saturating_add(1);
            this.link_frames_deferred_for_groups += 1;
            return false;
        }
        native_view_layout.apply_composited(&this, scene, composited.groups);
        native_views::update_background(&mut this, scene);
        native_views::scene_drawn(&mut this, scene);
        this.renderer.set_composited_targets(composited.targets);
        let uses_chrome_surfaces = this.renderer.uses_chrome_surfaces();
        let present = || self.present_and_place(this, drawable, scene, native_view_layout);
        let drew = if uses_chrome_surfaces {
            liquid_glass::with_disabled_actions(present)
        } else {
            present()
        };
        if !presents_material_changes {
            if drew
                && material_changes
                && metal_frames
                    .as_ref()
                    .is_some_and(|frames| frames.is_in_gesture_mode())
            {
                self.0.lock().material_change_presents += 1;
            }
            return drew;
        }
        let mut this = self.0.lock();
        if onset {
            this.frame_drawable_discarded = !drew;
        } else {
            this.renderer.set_presents_with_transaction(false);
            if restart_link {
                this.start_display_link(&self.0);
            }
        }
        if drew {
            this.material_change_presents += 1;
        }
        drew
    }

    fn prepare_composited(
        &self,
        groups: &[gpui::CompositedGroup],
        drawable: &frame_drawable::FrameDrawable,
    ) -> composited_groups::Prepared {
        let frame_size = match drawable {
            frame_drawable::FrameDrawable::Unavailable => {
                return composited_groups::Prepared::none();
            }
            frame_drawable::FrameDrawable::Acquired(acquired) => Some(acquired),
            frame_drawable::FrameDrawable::Supplied => None,
        };
        let acquire = |groups: &[gpui::CompositedGroup]| {
            let mut this = self.0.lock();
            if this.renderer.records_frames() {
                return Vec::new();
            }
            let Some(main) = this.renderer.layer().map(|layer| layer.retain()) else {
                return Vec::new();
            };
            let frame_format = frame_size
                .map(|acquired| {
                    let texture = objc2_quartz_core::CAMetalDrawable::texture(&**acquired);
                    objc2_metal::MTLTexture::pixelFormat(&*texture)
                })
                .or_else(|| this.renderer.supplied_drawable_format());
            if frame_format.is_some_and(|format| format != main.pixelFormat()) {
                return Vec::new();
            }
            let window = frame_size
                .map(|acquired| {
                    let texture = objc2_quartz_core::CAMetalDrawable::texture(&**acquired);
                    size(
                        DevicePixels(objc2_metal::MTLTexture::width(&*texture) as i32),
                        DevicePixels(objc2_metal::MTLTexture::height(&*texture) as i32),
                    )
                })
                .or_else(|| this.renderer.supplied_drawable_size())
                .unwrap_or_else(|| {
                    let drawable_size = main.drawableSize();
                    size(
                        DevicePixels(drawable_size.width as i32),
                        DevicePixels(drawable_size.height as i32),
                    )
                });
            let scale_factor = f64::from(this.scale_factor());
            this.composited_groups
                .layers_for(groups, &main, scale_factor, window)
        };
        composited_groups::prepare(groups, acquire)
    }

    fn usable_drawable(
        &self,
        drawable: frame_drawable::FrameDrawable,
    ) -> frame_drawable::FrameDrawable {
        let frame_drawable::FrameDrawable::Acquired(acquired) = drawable else {
            return drawable;
        };
        if self.0.lock().can_draw_acquired(&acquired) {
            frame_drawable::FrameDrawable::Acquired(acquired)
        } else {
            frame_drawable::FrameDrawable::Unavailable
        }
    }

    fn present_and_place(
        &self,
        mut this: parking_lot::MutexGuard<'_, MacWindowState>,
        drawable: frame_drawable::FrameDrawable,
        scene: &gpui::Scene,
        mut native_view_layout: native_views::Layout,
    ) -> bool {
        if this.renderer.presents_with_transaction() || this.renderer.uses_chrome_surfaces() {
            let interval = this.cached_refresh_interval();
            this.renderer.set_display_refresh_interval(interval);
        }
        let watch =
            |this: &MacWindowState,
             drawable: &ProtocolObject<dyn objc2_quartz_core::CAMetalDrawable>| {
                if let FrameSource::Metal(frames) = &this.frame_source
                    && let Some(drawable) = this.renderer.observable_drawable(drawable)
                {
                    if this.in_frame_callback {
                        frames.watch_gesture_display(drawable);
                    }
                    if let Some(log) = &*frames.latency_log() {
                        log.watch(drawable, this.deferred_presents.oldest_input());
                    }
                }
            };
        let drew = match drawable {
            frame_drawable::FrameDrawable::Acquired(drawable)
                if !this.renderer.is_display_link_attached() =>
            {
                if this.can_draw_acquired(&drawable) {
                    watch(&this, &drawable);
                    frame_drawable::draw_into(&mut this.renderer, drawable, scene)
                } else {
                    log::warn!("skipped a frame: acquired a parked-size drawable");
                    false
                }
            }
            frame_drawable::FrameDrawable::Unavailable => {
                this.unavailable_drawables += 1;
                let pending = this.drawable_acquisition.is_pending();
                let failures = this.unpresented_frames;
                this.commit_request
                    .retry_after_acquisition(pending, failures);
                log::warn!("skipped a frame: the layer had no drawable to give");
                false
            }
            _ => {
                if let Some(drawable) = this.renderer.supplied_drawable() {
                    watch(&this, drawable);
                }
                this.renderer.draw(scene).is_some()
            }
        };
        if drew {
            this.debug_stall.presented();
            this.fetch_service.presented();
            this.commit_frame_drew |= this.in_commit_frame;
            this.pending_drawable_size = None;
            crate::fast::anchored_popup::drawn(&this);
            this.unpresented_frames = 0;
            let needs_idle_park = this.note_idle_park_activity();
            if let Some(present) = this.renderer.take_deferred_present() {
                this.last_present_deferred = true;
                if let FrameSource::Metal(frames) = &this.frame_source {
                    if this.in_frame_callback {
                        native_view_layout.deferred_gesture = frames.deferred_gesture();
                    }
                    if let Some(log) = &*frames.latency_log() {
                        native_view_layout.deferred_input = log.defer();
                    }
                }
                this.deferred_presents.push(present, native_view_layout);
                drop(this);
                if needs_idle_park {
                    schedule_idle_park(&self.0);
                }
                return true;
            }
            this.last_present_deferred = false;
            let native_view_layout = this.deferred_presents.supersede_all(native_view_layout);
            drop(this);
            native_views::apply_layout(&self.0, native_view_layout);
            if needs_idle_park {
                schedule_idle_park(&self.0);
            }
        } else {
            this.frame_drawable_discarded |= this.in_frame_callback;
            this.unpresented_frames = this.unpresented_frames.saturating_add(1);
            this.layouts_held_for_present += 1;
        }
        drew
    }

    pub fn active_window() -> Option<AnyWindowHandle> {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let key_window: *mut AnyObject = msg_send![app, keyWindow];
            let main_window: *mut AnyObject = msg_send![app, mainWindow];
            normal_window_state(key_window)
                .or_else(|| normal_window_state(main_window))
                .map(|window_state| window_state.lock().handle)
        }
    }

    pub fn ordered_windows() -> Vec<AnyWindowHandle> {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let windows: *mut AnyObject = msg_send![app, orderedWindows];
            let count: NSUInteger = msg_send![windows, count];

            let mut window_handles = Vec::new();
            for i in 0..count {
                let window: *mut AnyObject = msg_send![windows, objectAtIndex:i];
                if let Some(window_state) = normal_window_state(window) {
                    window_handles.push(window_state.lock().handle);
                }
            }

            window_handles
        }
    }

    pub fn trim_memory_all() {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if app.is_null() {
                return;
            }
            let windows: *mut AnyObject = msg_send![app, windows];
            if windows.is_null() {
                return;
            }
            let count: NSUInteger = msg_send![windows, count];
            let mut states = Vec::with_capacity(count as usize);
            for i in 0..count {
                let window: *mut AnyObject = msg_send![windows, objectAtIndex:i];
                if let Some(window_state) = normal_window_state(window) {
                    states.push(window_state);
                }
            }
            for window_state in states {
                let Some(mut lock) = window_state.try_lock() else {
                    continue;
                };
                if lock.closed.load(Ordering::Acquire)
                    || lock.in_frame_callback
                    || lock.in_commit_frame
                    || lock.in_link_step
                {
                    continue;
                }
                let hidden = !lock.is_occlusion_visible()
                    || lock.native_window().isMiniaturized()
                    || !lock.native_window().isVisible();
                if hidden {
                    lock.park_drawables();
                }
                lock.renderer.trim_unused_memory();
            }
        }
    }

    pub fn get_user_tabbing_preference() -> Option<UserTabbingPreference> {
        unsafe {
            let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
            let domain = static_ns_string!("NSGlobalDomain");
            let key = static_ns_string!("AppleWindowTabbingMode");

            let dict: *mut AnyObject = msg_send![defaults, persistentDomainForName: domain];
            let value: *mut AnyObject = if !dict.is_null() {
                msg_send![dict, objectForKey: key]
            } else {
                ptr::null_mut::<AnyObject>()
            };

            let value_str = if !value.is_null() {
                CStr::from_ptr(msg_send![value, UTF8String]).to_string_lossy()
            } else {
                "".into()
            };

            match value_str.as_ref() {
                "manual" => Some(UserTabbingPreference::Never),
                "always" => Some(UserTabbingPreference::Always),
                _ => Some(UserTabbingPreference::InFullScreen),
            }
        }
    }
}

impl Drop for MacWindow {
    fn drop(&mut self) {
        let host_closed = self.0.lock().closed.swap(true, Ordering::AcqRel);
        native_views::cancel_pending(&self.0);
        let mut this = self.0.lock();
        this.traffic_light_watch = None;
        drop(this.accesskit_adapter.take());
        this.pending_a11y_updates.clear();
        this.pending_a11y_focus = None;
        let glass = this.liquid_glass.take();
        let effects = this.visual_effects.take();
        let composited_groups = std::mem::take(&mut this.composited_groups);
        let backdrop = this.backdrop.take();
        let native_views = this.native_views.detach_all();
        key_appearance::forget(this.native_window());
        let window = this.native_window;
        let sheet_parent = this.sheet_parent.take();
        match &mut this.frame_source {
            FrameSource::Metal(metal_frames) => {
                metal_frames.replace(None);
                metal_frames.set_latency_sink(None);
            }
            FrameSource::DisplayLink(frame_source) => drop(frame_source.take()),
        }
        this.renderer.set_display_link_attached(false);
        this.renderer.destroy();
        drop(this.input_latency_delivery.take());
        drop(this.fetch_landed.take());
        this.input_latency_callback = None;
        this.stop_deferred_presents();
        let detached = this.host.as_mut().and_then(hosted::Host::detach);
        if this.host.is_none() {
            unsafe {
                let _: () =
                    msg_send![this.native_window, setDelegate: ptr::null_mut::<AnyObject>()];
            }
        }
        this.input_handler.take();
        this.visibility_callback.take();
        let blurred_view = this.blurred_view.take();
        let hidden_sharing_indicator = this.take_hidden_sharing_indicator();
        if let Some(mut detached) = detached {
            if !host_closed {
                if layout_writes::in_layout_or_display_callback()
                    || this.holds_traffic_lights_for_sheet()
                {
                    this.schedule_host_button_restore();
                } else {
                    this.restore_traffic_light();
                }
            }
            let foreground_executor = this.foreground_executor.clone();
            drop(this);
            for view in &native_views {
                native_views::note_native_view_hiding(view);
            }
            let in_callbacks = layout_writes::in_layout_or_display_callback();
            if !host_closed {
                if in_callbacks {
                    detached.defer_chrome_restore();
                } else {
                    detached.restore_chrome();
                    if let Some(indicator) = &hidden_sharing_indicator {
                        indicator.setHidden(false);
                    }
                }
            }
            foreground_executor
                .spawn(async move {
                    layout_writes::after_callbacks().await;
                    if !host_closed && in_callbacks {
                        detached.restore_chrome();
                        if let Some(indicator) = &hidden_sharing_indicator {
                            indicator.setHidden(false);
                        }
                    }
                    detached.finish(native_views.into_iter().chain(blurred_view), host_closed);
                    if let Some(glass) = glass {
                        glass.remove();
                    }
                    if let Some(effects) = effects {
                        effects.remove();
                    }
                    composited_groups.remove();
                    if let Some(backdrop) = backdrop {
                        backdrop.remove();
                    }
                })
                .detach();
            return;
        }
        let foreground_executor = this.foreground_executor.clone();
        drop(this);
        for view in &native_views {
            native_views::note_native_view_hiding(view);
        }
        drop((
            glass,
            effects,
            composited_groups,
            backdrop,
            native_views,
            blurred_view,
        ));
        foreground_executor
            .spawn(async move {
                layout_writes::after_callbacks().await;
                unsafe {
                    if let Some(parent) = sheet_parent {
                        let _: () = msg_send![parent, endSheet: window];
                    }
                    let _: () = msg_send![window, close];
                    let _: *mut AnyObject = msg_send![window, autorelease];
                }
            })
            .detach();
    }
}

/// Calls `f` if the window is not closed.
///
/// This should be used when spawning foreground tasks interacting with the
/// window, as some messages will end hard faulting if dispatched to no longer
/// valid window handles.
fn if_window_not_closed(closed: Arc<AtomicBool>, f: impl FnOnce()) {
    if !closed.load(Ordering::Acquire) {
        f();
    }
}

fn zoom_window(state: &Rc<Mutex<MacWindowState>>, fill: bool) {
    let mut lock = state.lock();
    if lock.zoom_drawable_size.is_some() {
        return;
    }
    let window = lock.native_window;
    let was_occluded = lock.drawable_parking.is_occlusion_parked();
    lock.unpark_drawables();
    let current = lock.content_size().to_device_pixels(lock.scale_factor());
    let target = lock
        .native_window()
        .screen()
        .map(|screen| {
            let visible = screen.visibleFrame().size;
            size(px(visible.width as f32), px(visible.height as f32))
                .to_device_pixels(lock.scale_factor())
        })
        .unwrap_or(current);
    let capacity = current.max(&target);
    lock.zoom_drawable_size = Some(capacity);
    if was_occluded || capacity != current {
        lock.set_drawable_size(capacity);
        gesture_present::present_resize(state, lock);
        if state.lock().closed.load(Ordering::Acquire) {
            return;
        }
    } else {
        drop(lock);
    }
    unsafe {
        let supports_fill: Bool = msg_send![window, respondsToSelector: sel!(_zoomFill:)];
        if fill && supports_fill.as_bool() {
            let _: () = msg_send![window, _zoomFill: ptr::null_mut::<AnyObject>()];
        } else {
            let _: () = msg_send![window, zoom: ptr::null_mut::<AnyObject>()];
        }
    }
    let mut lock = state.lock();
    lock.zoom_drawable_size = None;
    if lock.closed.load(Ordering::Acquire) {
        return;
    }
    if was_occluded && !lock.is_occlusion_visible() {
        lock.exit_gesture_mode();
        lock.stop_display_link();
        lock.park_drawables();
    }
    let actual = lock.content_size().to_device_pixels(lock.scale_factor());
    if drawable_parking::layer_drawable_size(&lock.renderer) != Some(actual) {
        lock.set_drawable_size(actual);
        gesture_present::present_resize(state, lock);
    }
}

impl PlatformWindow for MacWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.0.as_ref().lock().bounds()
    }

    fn window_bounds(&self) -> WindowBounds {
        self.0.as_ref().lock().window_bounds()
    }

    fn is_maximized(&self) -> bool {
        self.0.lock().native_window().isZoomed()
    }

    fn content_size(&self) -> Size<Pixels> {
        self.0.as_ref().lock().content_size()
    }

    fn resize(&mut self, size: Size<Pixels>) {
        let this = self.0.lock();
        let window = this.native_window;
        let closed = this.closed.clone();
        this.foreground_executor
            .spawn(async move {
                layout_writes::after_callbacks().await;
                if_window_not_closed(closed, || unsafe {
                    let _: () = msg_send![window, setContentSize: NSSize {
                        width: size.width.as_f32() as f64,
                        height: size.height.as_f32() as f64,
                    }];
                })
            })
            .detach();
    }

    fn merge_all_windows(&self) {
        let this = self.0.lock();
        let window = this.native_window;
        let closed = this.closed.clone();
        this.foreground_executor
            .spawn(async move {
                if_window_not_closed(closed, || unsafe {
                    let _: () = msg_send![window, mergeAllWindows: ptr::null_mut::<AnyObject>()];
                });
            })
            .detach();
    }

    fn move_tab_to_new_window(&self) {
        let this = self.0.lock();
        let window = this.native_window;
        let closed = this.closed.clone();
        this.foreground_executor
            .spawn(async move {
                let check = closed.clone();
                if_window_not_closed(closed, || unsafe {
                    let _: () = msg_send![window, moveTabToNewWindow: ptr::null_mut::<AnyObject>()];
                    if !check.load(Ordering::Acquire) {
                        let _: () =
                            msg_send![window, makeKeyAndOrderFront: ptr::null_mut::<AnyObject>()];
                    }
                });
            })
            .detach();
    }

    fn toggle_window_tab_overview(&self) {
        let native_window = self.0.lock().native_window;
        unsafe {
            let _: () = msg_send![native_window, toggleTabOverview:ptr::null_mut::<AnyObject>()];
        }
    }

    fn set_tabbing_identifier(&self, tabbing_identifier: Option<String>) {
        let native_window = self.0.lock().native_window;
        unsafe {
            let allows_automatic_window_tabbing = tabbing_identifier.is_some();
            if allows_automatic_window_tabbing {
                let () = msg_send![class!(NSWindow), setAllowsAutomaticWindowTabbing: Bool::YES];
            } else {
                let () = msg_send![class!(NSWindow), setAllowsAutomaticWindowTabbing: Bool::NO];
            }

            if let Some(tabbing_identifier) = tabbing_identifier {
                let tabbing_id = ns_string(tabbing_identifier.as_str());
                let _: () = msg_send![native_window, setTabbingIdentifier: tabbing_id];
            } else {
                let _: () =
                    msg_send![native_window, setTabbingIdentifier:ptr::null_mut::<AnyObject>()];
            }
        }
    }

    fn native_window_state(&self) -> Option<Vec<u8>> {
        let native_window = {
            let state = self.0.lock();
            if state.is_fullscreen() || state.simple_fullscreen_state.is_some() {
                return None;
            }
            state.native_window
        };
        // SAFETY: `native_window` is a live `NSWindow` retained by this window's state, and the
        // selectors below are AppKit/Foundation methods sent with their documented signatures. The
        // archived bytes are copied into an owned `Vec` before the objects we allocated are
        // released, so no pointer into Objective-C memory escapes this block.
        unsafe {
            let archiver: *mut AnyObject = msg_send![class!(NSKeyedArchiver), alloc];
            let archiver: *mut AnyObject =
                msg_send![archiver, initRequiringSecureCoding: Bool::YES];
            if archiver.is_null() {
                log::warn!("failed to create an archiver for the native window state");
                return None;
            }
            let delegate: *mut AnyObject = msg_send![WINDOW_STATE_ARCHIVER_DELEGATE_CLASS, new];
            let _: () = msg_send![archiver, setDelegate: delegate];
            let _: () = msg_send![native_window, encodeRestorableStateWithCoder: archiver];
            let _: () = msg_send![archiver, finishEncoding];
            // The archiver holds a weak reference to its delegate; clear it before the delegate
            // is released below.
            let _: () = msg_send![archiver, setDelegate: ptr::null_mut::<AnyObject>()];

            let data: *mut AnyObject = msg_send![archiver, encodedData];
            let bytes: *const c_void = if data.is_null() {
                ptr::null()
            } else {
                msg_send![data, bytes]
            };
            let state = if bytes.is_null() {
                log::warn!("the archiver produced no data for the native window state");
                None
            } else {
                let length: NSUInteger = msg_send![data, length];
                Some(std::slice::from_raw_parts(bytes.cast::<u8>(), length).to_vec())
            };

            let _: () = msg_send![delegate, release];
            let _: () = msg_send![archiver, release];
            state
        }
    }

    fn restore_native_window_state(&self, state: &[u8]) {
        if state.is_empty() {
            return;
        }
        let native_window = self.0.lock().native_window;
        // SAFETY: `native_window` is a live `NSWindow` retained by this window's state. The NSData,
        // NSKeyedUnarchiver and `restoreStateWithCoder:` selectors are sent with their documented
        // signatures, and the `NSData` only borrows `state` for the duration of this synchronous
        // call (it is consumed before `state` could be freed).
        unsafe {
            let data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: state.as_ptr().cast::<c_void>(),
                length: state.len()
            ];
            if data.is_null() {
                log::warn!(
                    "failed to wrap {} bytes of native window state",
                    state.len()
                );
                return;
            }

            // On macOS < 15 the `NSWindowRestoresWorkspaceAtLaunch` user default controls whether
            // the window is restored to its original Space. On macOS 15+ that default is broken
            // (FB15644170), and the `_windowRestorationOptions` override on our unarchiver subclass
            // handles it instead.
            if !is_macos_version_at_least(NSOperatingSystemVersion {
                majorVersion: 15,
                minorVersion: 0,
                patchVersion: 0,
            }) {
                RESTORES_WORKSPACE_AT_LAUNCH_DEFAULT.call_once(|| {
                    let defaults: *mut AnyObject =
                        msg_send![class!(NSUserDefaults), standardUserDefaults];
                    let key = ns_string("NSWindowRestoresWorkspaceAtLaunch");
                    let yes_value: *mut AnyObject =
                        msg_send![class!(NSNumber), numberWithBool: Bool::YES];
                    let dict: *mut AnyObject = msg_send![
                        class!(NSDictionary),
                        dictionaryWithObject: yes_value,
                        forKey: key
                    ];
                    let _: () = msg_send![defaults, registerDefaults: dict];
                });
            }

            let unarchiver: *mut AnyObject = msg_send![WINDOW_STATE_UNARCHIVER_CLASS, alloc];
            let mut error: *mut AnyObject = ptr::null_mut::<AnyObject>();
            let unarchiver: *mut AnyObject =
                msg_send![unarchiver, initForReadingFromData: data, error: &mut error];
            if unarchiver.is_null() {
                log::warn!(
                    "failed to unarchive the native window state: {}",
                    ns_error_description(error)
                );
                return;
            }
            let _: () = msg_send![native_window, restoreStateWithCoder: unarchiver];
            let error: *mut AnyObject = msg_send![unarchiver, error];
            if !error.is_null() {
                log::warn!(
                    "failed to restore the native window state: {}",
                    ns_error_description(error)
                );
            }
            let _: () = msg_send![unarchiver, release];
        }
    }

    fn set_native_titlebar_visibility(&self, visible: bool) {
        let mut state = self.0.lock();
        state.native_titlebar_visible = visible;
        if layout_writes::in_layout_or_display_callback() {
            state.pending_titlebar_visibility = true;
            drop(state);
            schedule_traffic_light_layout(&self.0);
        } else {
            state.update_native_titlebar_visibility();
        }
    }

    fn set_traffic_light_position(&self, position: Point<Pixels>) {
        let mut state = self.0.lock();
        let request = state.traffic_light_requests.request(position);
        if state.draws_a_frame() {
            return;
        }
        if layout_writes::in_layout_or_display_callback() {
            drop(state);
            schedule_traffic_light_layout(&self.0);
            return;
        }
        state.apply_traffic_light_request(request);
    }

    fn scale_factor(&self) -> f32 {
        self.0.as_ref().lock().scale_factor()
    }

    fn appearance(&self) -> WindowAppearance {
        self.0.lock().appearance()
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        let display_id = self.0.lock().display_id()?;
        Some(Rc::new(MacDisplay(display_id)))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        let lock = self.0.lock();
        let position = lock.native_window().mouseLocationOutsideOfEventStream();
        convert_mouse_position(position, lock.view_frame())
    }

    fn modifiers(&self) -> Modifiers {
        current_modifiers()
    }

    fn capslock(&self) -> Capslock {
        current_capslock()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.0.as_ref().lock().input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.as_ref().lock().input_handler.take()
    }

    fn prompt(
        &self,
        level: PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        // NSAlert's first button keeps Return and Cancel keeps Escape, but the keyboard
        // focus (and therefore Space) defaults to Cancel, leaving the middle button of
        // prompts like "Save / Don't Save / Cancel" unreachable from the keyboard. Move
        // the initial focus onto the last non-cancel, non-default button instead.
        let initial_focus_ix = answers
            .iter()
            .enumerate()
            .rev()
            .find(|(_, label)| !label.is_cancel())
            .map(|(ix, _)| ix)
            .filter(|&ix| ix > 0);

        let alert = NSAlert::new(self.1);
        alert.setAlertStyle(match level {
            PromptLevel::Critical => NSAlertStyle::Critical,
            PromptLevel::Warning => NSAlertStyle::Warning,
            PromptLevel::Info => NSAlertStyle::Informational,
        });
        let message = NSString::from_str(msg);
        alert.setMessageText(message.as_ref());

        if let Some(detail) = detail {
            let detail_text = NSString::from_str(detail);
            alert.setInformativeText(detail_text.as_ref());
        }

        let mut initial_focus_button: Option<Retained<NSButton>> = None;
        for (ix, answer) in answers.iter().enumerate() {
            let title = NSString::from_str(answer.label());
            let button = alert.addButtonWithTitle(&title);
            button.setTag(ix as NSInteger);

            if answer.is_cancel() {
                if let Some(key) = core::char::from_u32(crate::events::ESCAPE_KEY as u32) {
                    let key = NSString::from_str(&key.to_string());
                    button.setKeyEquivalent(&key);
                }
            } else if Some(ix) == initial_focus_ix {
                initial_focus_button = Some(button);
            }
        }

        if let Some(button) = initial_focus_button {
            alert.window().setInitialFirstResponder(Some(&button));
        }

        let (done_tx, done_rx) = oneshot::channel();
        let done_tx = Cell::new(Some(done_tx));

        let block = RcBlock::new(move |answer: NSInteger| {
            if let Some(done_tx) = done_tx.take() {
                let _ = done_tx.send(answer.try_into().unwrap());
            }
        });

        let lock = self.0.lock();
        let native_window = lock.native_window;
        let closed = lock.closed.clone();
        let executor = lock.foreground_executor.clone();
        executor
            .spawn(async move {
                if !closed.load(Ordering::Acquire) {
                    let sheet_window: &NSWindow = unsafe { &*(native_window as *const NSWindow) };

                    alert.beginSheetModalForWindow_completionHandler(sheet_window, Some(&block));
                }
            })
            .detach();

        Some(done_rx)
    }

    fn activate(&self) {
        let lock = self.0.lock();
        lock.cached_is_active.set(None);
        let window = lock.native_window;
        let view = lock.native_view.as_ptr();
        let closed = lock.closed.clone();
        let executor = lock.foreground_executor.clone();
        executor
            .spawn(async move {
                if !closed.load(Ordering::Acquire) {
                    let window = unsafe { &*window.cast::<NSWindow>() };
                    let app: *mut AnyObject =
                        unsafe { msg_send![class!(NSApplication), sharedApplication] };
                    let app_active: Bool = unsafe { msg_send![app, isActive] };
                    let ordered_index: NSInteger = unsafe { msg_send![window, orderedIndex] };
                    if activation_is_redundant(
                        app_active.as_bool(),
                        window.isKeyWindow(),
                        window.isVisible(),
                        window.isMiniaturized(),
                        ordered_index,
                    ) {
                        return;
                    }
                    if !window.isVisible() {
                        let view = unsafe { &*view.cast::<NSView>() };
                        view.setNeedsDisplay(true);
                    }
                    window.makeKeyAndOrderFront(None);
                }
            })
            .detach();
    }

    fn request_attention(&self) {
        if self.is_active() {
            return;
        }

        let executor = self.0.lock().foreground_executor.clone();
        executor
            .spawn(async move {
                unsafe {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    let _: NSInteger = msg_send![app, requestUserAttention: NSRequestUserAttentionType::InformationalRequest];
                }
            })
            .detach();
    }

    fn is_active(&self) -> bool {
        self.0.lock().is_active()
    }

    fn visibility(&self) -> WindowVisibility {
        visibility(&self.0.lock())
    }

    fn presentation_health(&self) -> PresentationHealth {
        let state = self.0.lock();
        let window = state.native_window();
        PresentationHealth {
            key: window.isKeyWindow(),
            main: window.isMainWindow(),
            on_screen: window.isVisible() && visibility(&state).is_visible(),
            display_link_attached: state.frame_source_attached(),
            drawables_parked: state.drawable_parking.is_parked(),
            pending_presents: state
                .unpresented_frames
                .saturating_add(u32::try_from(state.deferred_presents.len()).unwrap_or(u32::MAX)),
            renderer: Some(renderer_health::of(&state)),
        }
    }

    // is_hovered is unused on macOS. See Window::is_window_hovered.
    fn is_hovered(&self) -> bool {
        false
    }

    fn set_title(&mut self, title: &str) {
        let generation = {
            let mut lock = self.0.lock();
            lock.title_generation = lock.title_generation.wrapping_add(1);
            lock.title_generation
        };
        if layout_writes::in_layout_or_display_callback() {
            let title = title.to_owned();
            after_window_callbacks(&self.0, move |state| {
                if state.lock().title_generation == generation {
                    apply_title(state, &title);
                }
            });
        } else {
            apply_title(&self.0, title);
        }
    }

    fn get_title(&self) -> String {
        unsafe {
            let title: *mut AnyObject = msg_send![self.0.lock().native_window, title];
            if title.is_null() {
                "".to_string()
            } else {
                title.to_str().to_string()
            }
        }
    }

    fn set_app_id(&mut self, _app_id: &str) {}

    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        let opaque = background_appearance == WindowBackgroundAppearance::Opaque;
        {
            let mut this = self.0.as_ref().lock();
            this.background_appearance = background_appearance;
            this.renderer.update_transparency(!opaque);
            this.native_views.background = None;
            if let Some(host) = &mut this.host {
                host.save_chrome();
            }
        }
        apply_background_appearance(&self.0);
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.0.as_ref().lock().background_appearance
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn set_edited(&mut self, edited: bool) {
        let generation = {
            let mut lock = self.0.lock();
            lock.edited_generation = lock.edited_generation.wrapping_add(1);
            lock.edited_generation
        };
        if layout_writes::in_layout_or_display_callback() {
            after_window_callbacks(&self.0, move |state| {
                if state.lock().edited_generation == generation {
                    apply_edited(state, edited);
                }
            });
        } else {
            apply_edited(&self.0, edited);
        }
    }

    fn set_document_path(&self, path: Option<&std::path::Path>) {
        let generation = {
            let mut lock = self.0.lock();
            lock.document_path_generation = lock.document_path_generation.wrapping_add(1);
            lock.document_path_generation
        };
        if layout_writes::in_layout_or_display_callback() {
            let filename = path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            after_window_callbacks(&self.0, move |state| {
                if state.lock().document_path_generation == generation {
                    apply_document_path(state, &filename);
                }
            });
        } else {
            let filename = path.map(|p| p.to_string_lossy());
            apply_document_path(&self.0, filename.as_deref().unwrap_or(""));
        }
    }

    fn show_character_palette(&self) {
        let this = self.0.lock();
        let window = this.native_window;
        let closed = this.closed.clone();
        this.foreground_executor
            .spawn(async move {
                if_window_not_closed(closed, || unsafe {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    let _: () = msg_send![app, orderFrontCharacterPalette: window];
                });
            })
            .detach();
    }

    fn minimize(&self) {
        let window = self.0.lock().native_window;
        unsafe {
            let _: () = msg_send![window, miniaturize: ptr::null_mut::<AnyObject>()];
        }
    }

    fn zoom(&self) {
        after_window_callbacks(&self.0, |state| zoom_window(state, false));
    }

    fn toggle_fullscreen(&self) {
        let this = self.0.lock();
        let window = this.native_window;
        let closed = this.closed.clone();
        this.foreground_executor
            .spawn(async move {
                if_window_not_closed(closed, || unsafe {
                    let _: () = msg_send![window, toggleFullScreen: ptr::null_mut::<AnyObject>()];
                })
            })
            .detach();
    }

    fn toggle_simple_fullscreen(&self) {
        let state = self.0.clone();
        let (foreground_executor, closed) = {
            let this = self.0.lock();
            (this.foreground_executor.clone(), this.closed.clone())
        };
        foreground_executor
            .spawn(async move {
                if_window_not_closed(closed, move || {
                    let (native_window, native_view, plan) = {
                        let mut lock = state.lock();
                        (
                            lock.native_window,
                            lock.native_view.as_ptr(),
                            lock.toggle_simple_fullscreen(),
                        )
                    };
                    if let Some(plan) = plan {
                        unsafe { apply_simple_fullscreen_plan(native_window, native_view, plan) };
                        state.lock().invalidate_geometry_cache();
                    }
                })
            })
            .detach();
    }

    fn is_simple_fullscreen(&self) -> bool {
        self.0.lock().simple_fullscreen_state.is_some()
    }

    fn is_fullscreen(&self) -> bool {
        self.0.lock().is_fullscreen()
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.as_ref().lock().request_frame_callback = Some(callback);
    }

    fn on_display_time(
        &self,
        callback: Arc<dyn Fn(usize, Duration) + Send + Sync>,
    ) -> Option<Rc<Cell<Option<usize>>>> {
        let mut lock = self.0.lock();
        if lock.closed.load(Ordering::Acquire) {
            return None;
        }
        Some(lock.renderer.set_display_time_callback(callback))
    }

    fn on_input_latency(&self, callback: Option<Box<dyn FnMut(InputLatencySample)>>) {
        let mut lock = self.0.lock();
        let FrameSource::Metal(metal_frames) = &lock.frame_source else {
            lock.input_latency_callback = callback;
            return;
        };
        let metal_frames = metal_frames.clone();
        if callback.is_some() {
            let delivery = lock
                .input_latency_delivery
                .get_or_insert_with(|| InputLatencyDelivery::new(Rc::downgrade(&self.0)));
            metal_frames.set_latency_sink(Some(delivery.sink.clone()));
        } else {
            metal_frames.set_latency_sink(None);
            lock.input_latency_delivery = None;
        }
        lock.input_latency_callback = callback;
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> gpui::DispatchEventResult>) {
        self.0.as_ref().lock().event_callback = Some(callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.as_ref().lock().activate_callback = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        let mut state = self.0.lock();
        state.last_visibility = Some(visibility(&state));
        state.visibility_callback = Some(callback);
    }

    fn on_hover_status_change(&self, _: Box<dyn FnMut(bool)>) {}

    fn on_idle_park(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().idle_park_callback = Some(callback);
    }

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.as_ref().lock().resize_callback = Some(callback);
    }

    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().display_changed_callback = Some(callback);
    }

    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().moved_callback = Some(callback);
    }

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.as_ref().lock().should_close_callback = Some(callback);
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.as_ref().lock().close_callback = Some(callback);
    }

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.lock().appearance_changed_callback = Some(callback);
    }

    fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>> {
        unsafe {
            let windows: *mut AnyObject = msg_send![self.0.lock().native_window, tabbedWindows];
            if windows.is_null() {
                return None;
            }

            let count: NSUInteger = msg_send![windows, count];
            let mut result = Vec::new();
            for i in 0..count {
                let window: *mut AnyObject = msg_send![windows, objectAtIndex:i];
                if msg_send![window, isKindOfClass: WINDOW_CLASS] {
                    let handle = get_window_state(&*window).lock().handle;
                    let title: *mut AnyObject = msg_send![window, title];
                    let title = SharedString::from(title.to_str().to_string());

                    result.push(SystemWindowTab::new(title, handle));
                }
            }

            Some(result)
        }
    }

    fn tab_bar_visible(&self) -> bool {
        unsafe {
            let tab_group: *mut AnyObject = msg_send![self.0.lock().native_window, tabGroup];
            if tab_group.is_null() {
                false
            } else {
                let tab_bar_visible: Bool = msg_send![tab_group, isTabBarVisible];
                tab_bar_visible == Bool::YES
            }
        }
    }

    fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().move_tab_to_new_window_callback = Some(callback);
    }

    fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().merge_all_windows_callback = Some(callback);
    }

    fn on_select_next_tab(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().select_next_tab_callback = Some(callback);
    }

    fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().select_previous_tab_callback = Some(callback);
    }

    fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>) {
        self.0.as_ref().lock().toggle_tab_bar_callback = Some(callback);
    }

    fn draw(&self, scene: &gpui::Scene) -> bool {
        self.0.lock().first_frame.forgo();
        self.draw_scene(scene, first_frame::Presentation::Normal)
    }

    fn draw_first_frame(&self, scene: &gpui::Scene) -> bool {
        let mut lock = self.0.lock();
        if !lock.first_frame.claim()
            || lock.drawable_parking.is_parked()
            || !drawable_parking::layer_drawable_size(&lock.renderer).is_some_and(|drawable_size| {
                first_frame::drawable_fits(
                    drawable_size,
                    lock.content_size().to_device_pixels(lock.scale_factor()),
                )
            })
        {
            drop(lock);
            wake_frame(&self.0);
            return false;
        }
        let presentation =
            first_frame::Presentation::first(lock.host.is_some(), lock.native_window().isVisible());
        let attached = lock.frame_source_attached();
        if attached {
            lock.stop_display_link();
        }
        let transaction = presentation == first_frame::Presentation::WithTransaction;
        if lock.renderer.presents_with_transaction() != transaction {
            lock.renderer.set_presents_with_transaction(transaction);
        }
        drop(lock);
        let drew = self.draw_scene(scene, presentation);
        let mut lock = self.0.lock();
        if transaction {
            lock.renderer.set_presents_with_transaction(false);
        }
        if !drew {
            lock.frame_demand.request();
        }
        lock.start_display_link(&self.0);
        if !drew {
            fetch_landing::arm_without_link(&mut lock);
        }
        drew
    }

    fn try_adopt_staged_native_view(
        &self,
        id: gpui::NativeViewId,
        view: NonNull<c_void>,
    ) -> Result<Option<Box<dyn std::any::Any>>> {
        native_views::try_adopt(&self.0, id, view)
    }

    unsafe fn attach_native_view(
        &self,
        id: gpui::NativeViewId,
        view: NonNull<c_void>,
    ) -> Option<Box<dyn std::any::Any>> {
        unsafe { native_views::attach(&self.0, id, view) }
    }

    fn set_focused_native_view(&self, id: Option<gpui::NativeViewId>) {
        native_views::set_focused(&self.0, id);
    }

    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        crate::fast::anchored_popup::set_input_region(self, region)
    }

    fn popup_host(&self) -> Option<&dyn gpui::PlatformPopupHost> {
        Some(self)
    }

    fn on_hit_test_native_view(
        &self,
        callback: Box<dyn FnMut(Point<Pixels>) -> Option<gpui::NativeViewId>>,
    ) {
        self.0.lock().native_views.hit_test_callback = Some(callback);
    }

    fn on_native_view_focused(&self, callback: Box<dyn FnMut(gpui::NativeViewId)>) {
        self.0.lock().native_views.focused_callback = Some(callback);
    }

    fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(KeyDownEvent) -> bool>) {
        self.0.lock().native_views.key_down_before_callback = Some(callback);
    }

    fn recover_frame_source(&self) -> bool {
        let mut lock = self.0.lock();
        if !renderer_health::may_recover(&lock) {
            return false;
        }
        let stalled_with = renderer_health::stall_flags(&lock);
        lock.exit_gesture_mode();
        lock.deferred_presents.invalidate_geometry();
        lock.renderer.release_chrome_surfaces();
        lock.frame_demand.request();
        lock.stop_display_link();
        lock.start_display_link(&self.0);
        let armed = lock.frame_source_running() || lock.commit_request.is_pending();
        if armed {
            lock.stalled_with = stalled_with;
            lock.stall_recoveries += 1;
            lock.debug_stall.recovered();
        }
        armed
    }

    fn liquid_glass_available(&self) -> bool {
        liquid_glass::liquid_glass_available()
    }

    fn composites_liquid_glass(&self) -> bool {
        true
    }

    fn composites_visual_effects(&self) -> bool {
        true
    }

    fn composites_opacity_groups(&self) -> bool {
        true
    }

    fn knocks_out_shadows(&self) -> bool {
        true
    }

    fn set_backdrop_layer(&self, spec: Option<BackdropLayerSpec>) {
        self.0.lock().backdrop_spec = spec.map(BackdropLayerSpec::sanitized);
        update_backdrop(&self.0);
    }

    fn set_backdrop_gradients(&self, gradients: gpui::BackdropGradients) {
        self.0.lock().backdrop_gradients = gradients.sanitized();
        update_backdrop(&self.0);
    }

    fn set_backdrop_layer_and_gradients(
        &self,
        spec: Option<BackdropLayerSpec>,
        gradients: gpui::BackdropGradients,
    ) {
        {
            let mut lock = self.0.lock();
            lock.backdrop_spec = spec.map(BackdropLayerSpec::sanitized);
            lock.backdrop_gradients = gradients.sanitized();
        }
        update_backdrop(&self.0);
    }

    fn set_keeps_key_appearance(&self, keeps: bool) {
        let mut this = self.0.lock();
        let window = this.native_window();
        if keeps && this.host.is_some() && !key_appearance::patch_hosted_class(window) {
            log::warn!("hosted window can't keep its key appearance");
            return;
        }
        key_appearance::set_keeps(window, keeps);
        let looks_key = backdrop_looks_key_window(window);
        if let Some(backdrop) = &this.backdrop {
            backdrop.set_keeps_key(keeps);
            backdrop.set_key(looks_key);
        }
        sync_effect_backings(&mut this, looks_key);
    }

    fn set_traffic_light_origin(&self, origin: Point<Pixels>) {
        self.set_traffic_light_position(origin);
    }

    fn set_traffic_light_alpha(&self, alpha: f32) {
        let mut state = self.0.lock();
        let alpha = f64::from(alpha.clamp(0.0, 1.0));
        if state.traffic_light_alpha == alpha {
            if !layout_writes::in_layout_or_display_callback() {
                state.sync_sharing_indicator();
            }
            return;
        }
        state.traffic_light_alpha = alpha;
        if layout_writes::in_layout_or_display_callback() {
            drop(state);
            schedule_traffic_light_layout(&self.0);
            return;
        }
        state.fade_traffic_lights();
    }

    fn set_native_view_corner_radius(&self, id: gpui::NativeViewId, radii: gpui::Corners<Pixels>) {
        native_views::set_corner_radius(&self.0, id, radii);
    }

    fn supports_native_view_warp(&self) -> bool {
        native_views::warp_available()
    }

    fn set_native_view_warp(&self, id: gpui::NativeViewId, warp: Option<gpui::NativeViewWarp>) {
        native_views::set_warp(&self.0, id, warp);
    }

    fn wake_native_view_behind(&self, id: gpui::NativeViewId, behind: gpui::NativeViewId) -> bool {
        let woken = native_views::wake_behind(&self.0, id, behind);
        if woken {
            let mut lock = self.0.lock();
            if let Some(wait) = lock.present_mode.wake_commit_yield(WAKE_COMMIT_YIELD) {
                lock.commit_request
                    .yield_until(std::time::Instant::now() + wait);
            }
        }
        woken
    }

    fn reveal_native_view(&self, id: gpui::NativeViewId) -> bool {
        native_views::reveal(&self.0, id)
    }

    fn draw_composed(&self, scene: gpui::ComposedScene<'_>) -> bool {
        crate::fast::composition::draw_composed(self, scene)
    }

    fn enable_window_composition(&self) -> anyhow::Result<()> {
        crate::fast::composition::enable_window_composition(&self.0)
    }

    fn create_native_surface(&self) -> anyhow::Result<Rc<dyn gpui::PlatformSurfaceAttachment>> {
        crate::fast::composition::create_native_surface(&self.0)
    }

    fn set_composition_order(
        &self,
        fast_surfaces: &[gpui::PlatformCompositionSurface],
    ) -> anyhow::Result<()> {
        crate::fast::composition::set_composition_order(&self.0, fast_surfaces)
    }

    // GPUI calls this without waking the frame waker when a window only needs
    // a present, so a paused Metal link must resume here too.
    fn schedule_frame(&self) {
        wake_frame(&self.0);
    }

    fn draw_with_next_commit(&self) {
        let mut lock = self.0.lock();
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        lock.note_frame_activity();
        if !lock.commit_request.request() {
            return;
        }
        drop(lock);
        schedule_commit_display(&self.0);
    }

    fn awaits_presentation(&self) -> bool {
        (1..=PRESENT_RETRIES).contains(&self.0.lock().unpresented_frames)
    }

    fn presented_stale_format(&self) -> bool {
        self.0.lock().renderer.presented_stale_format()
    }

    fn films_while_hidden(&self) -> bool {
        gpui::frame_tap::films_hidden_windows()
    }

    fn begin_material_motion(&self) {
        let mut lock = self.0.lock();
        if lock.closed.load(Ordering::Acquire) || lock.keeps_drawables_parked() {
            return;
        }
        let FrameSource::Metal(frames) = &lock.frame_source else {
            return;
        };
        if !frames.supports_gesture_present() {
            return;
        }
        frames.note_material_motion();
        if !frames.is_in_gesture_mode() {
            lock.pending_material_motion = true;
            if !lock.in_frame_callback && !lock.in_commit_frame {
                lock.request_direct_frame(&self.0);
            }
        }
    }

    fn continue_gesture_motion(&self) {
        let lock = self.0.lock();
        if lock.in_frame_callback
            && let FrameSource::Metal(frames) = &lock.frame_source
        {
            frames.continue_gesture_motion();
        }
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        self.0.lock().frame_demand.use_frame_waker();
        let window_state = Rc::downgrade(&self.0);
        Some(Rc::new(move || {
            if let Some(window_state) = window_state.upgrade() {
                wake_frame(&window_state);
            }
        }))
    }

    fn set_deep_color(&self, deep_color: bool) {
        let changed = {
            let mut lock = self.0.lock();
            match lock.renderer.set_deep_color(deep_color) {
                Ok(changed) => {
                    if changed {
                        lock.deferred_presents.release_stale();
                    }
                    changed
                }
                Err(error) => {
                    log::error!("failed to update window deep color to {deep_color}: {error:#}");
                    false
                }
            }
        };
        if changed {
            wake_frame(&self.0);
        }
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.lock().renderer.sprite_atlas().clone()
    }

    fn gpu_specs(&self) -> Option<gpui::GpuSpecs> {
        None
    }

    fn debug_state(&self) -> serde_json::Value {
        let state = self.0.lock();
        let window = state.native_window();
        let screen: *mut AnyObject = unsafe { msg_send![state.native_window, screen] };
        let frame = window.frame();
        let layer = state.renderer.layer().map(|layer| {
            let drawable_size = layer.drawableSize();
            serde_json::json!({
                "drawable_size": [drawable_size.width, drawable_size.height],
                "contents_scale": layer.contentsScale(),
            })
        });
        serde_json::json!({
            "window_number": window.windowNumber(),
            "occlusion_state_visible": window
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible),
            "films_while_hidden": state.films_while_hidden,
            "is_visible": window.isVisible(),
            "is_key_window": window.isKeyWindow(),
            "is_main_window": window.isMainWindow(),
            "is_miniaturized": window.isMiniaturized(),
            "is_on_active_space": window.isOnActiveSpace(),
            "screen_display_id": display_id_for_screen(screen),
            "frame": [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height],
            "backing_scale_factor": window.backingScaleFactor(),
            "present_mode": state.present_mode.debug_state(),
            "frame_source": match &state.frame_source {
                FrameSource::Metal(metal_frames) => metal_frames.debug_state(),
                FrameSource::DisplayLink(Some(frame_source)) => frame_source.debug_state(),
                FrameSource::DisplayLink(None) => serde_json::json!({
                    "kind": "CVDisplayLink",
                    "attached": false,
                }),
            },
            "renderer": renderer_health::with_health(serde_json::json!({
                "display_link_attached": state.renderer.is_display_link_attached(),
                "presents_with_transaction": state.renderer.presents_with_transaction(),
                "material_change_presents": state.material_change_presents,
                "transaction_presents_handed_off": state.renderer.transaction_presents_handed_off(),
                "unpresented_frames": state.unpresented_frames,
                "unavailable_drawables": state.unavailable_drawables,
                "drawable_acquisition_pending": state.drawable_acquisition.is_pending(),
                "presentation_required": state.commit_request.requested(),
                "commit_request_pending": state.commit_request.is_pending(),
                "layouts_held_for_present": state.layouts_held_for_present,
                "deferred_presents_pending": state.deferred_presents.len(),
                "deferred_presents_presented": state.deferred_presents.presented(),
                "deferred_presents_superseded": state.deferred_presents.superseded(),
                "traffic_light_pending": state.traffic_light_requests.pending().is_some(),
                "traffic_light_stale_dropped": state.traffic_light_requests.stale_dropped(),
                "layer": layer,
            }), &renderer_health::of(&state)),
            "composited_groups": {
                "frames": state.renderer.composited_frames(),
                "shown": state.composited_groups.shown(),
                "torn_down": state.composited_groups.torn_down(),
                "live": state.composited_groups.keys().len(),
                "placed": state.composited_groups.placed_keys().len(),
                "link_frames_deferred": state.link_frames_deferred_for_groups,
            },
            "request_frame_callback_installed": state.request_frame_callback.is_some(),
            "last_reported_visibility": state
                .last_visibility
                .map(|visibility| format!("{visibility:?}")),
            "activated_at_least_once": state.activated_least_once,
            "cursor": {
                "cached_style": state.cursor_style,
                "cached_visible": state.cursor_visible.load(Ordering::Relaxed),
            },
        })
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {
        let executor = self.0.lock().foreground_executor.clone();
        executor
            .spawn(async move {
                unsafe {
                    let input_context: *mut AnyObject =
                        msg_send![class!(NSTextInputContext), currentInputContext];
                    if input_context.is_null() {
                        return;
                    }
                    let _: () = msg_send![input_context, invalidateCharacterCoordinates];
                }
            })
            .detach()
    }

    fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool) {
        if self.0.lock().simple_fullscreen_state.is_some() {
            return;
        }
        after_window_callbacks(&self.0, move |state| unsafe {
            let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
            let domain = ns_string("NSGlobalDomain");
            let key = ns_string("AppleActionOnDoubleClick");
            let dict: *mut AnyObject = msg_send![defaults, persistentDomainForName: domain];
            let action: *mut AnyObject = if !dict.is_null() {
                msg_send![dict, objectForKey: key]
            } else {
                ptr::null_mut()
            };
            let action = if !action.is_null() {
                CStr::from_ptr(msg_send![action, UTF8String]).to_string_lossy()
            } else {
                "".into()
            };
            match action.as_ref() {
                "None" => {}
                "Minimize" => {
                    if is_minimizable {
                        let window = state.lock().native_window;
                        let _: () = msg_send![window, miniaturize: ptr::null_mut::<AnyObject>()];
                    }
                }
                _ if is_resizable => zoom_window(state, action == "Fill"),
                _ => {}
            }
        });
    }

    fn start_window_move(&self) {
        let press = self.0.lock().last_left_mouse_down_event.clone();
        crate::fast::composition::start_window_move(&self.0, press);
    }

    fn can_start_external_drag(&self) -> bool {
        true
    }

    fn primary_mouse_button_held(&self) -> bool {
        let pressed: NSUInteger = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
        synthetic_drag_button_is_pressed(Some(MouseButton::Left), pressed)
    }

    fn start_external_drag(&self, payload: &ExternalDragPayload) -> bool {
        let is_empty = match payload {
            ExternalDragPayload::Files(paths) => paths.entries().is_empty(),
            ExternalDragPayload::Text(text) => text.is_empty(),
        };
        if is_empty {
            log::warn!("start_external_drag declined: empty payload");
            return false;
        }

        let (native_view, last_left_mouse_down_event) = {
            let state = self.0.lock();
            (
                state.native_view.as_ptr(),
                state.last_left_mouse_down_event.clone(),
            )
        };

        let Some(last_left_mouse_down_event) = last_left_mouse_down_event else {
            log::warn!("start_external_drag declined: no retained left mouse down event");
            return false;
        };

        // SAFETY: This method runs on the AppKit/foreground path during drag initiation. The
        // native view/window are retained by MacWindowState, copied out under a short lock above,
        // and all pointers passed to Objective-C remain valid for their respective calls.
        unsafe {
            let event: *mut AnyObject = Retained::as_ptr(&last_left_mouse_down_event)
                .cast_mut()
                .cast();
            let dragging_items: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            // AppKit keeps this frame's distance from the event's location as the drag image's
            // offset from the cursor, so it has to stay anchored on `event`.
            let location: NSPoint = msg_send![event, locationInWindow];
            let frame = NSRect::new(
                NSPoint::new(location.x - 16., location.y - 16.),
                NSSize::new(32., 32.),
            );

            match payload {
                ExternalDragPayload::Files(paths) => {
                    for (path, is_directory) in paths.entries() {
                        // Preserve non-UTF-8 paths
                        let Ok(path_bytes) = CString::new(path.as_os_str().as_bytes()) else {
                            log::warn!(
                                "start_external_drag skipped path containing an interior nul byte"
                            );
                            continue;
                        };

                        let path_bytes = NonNull::new_unchecked(path_bytes.as_ptr().cast_mut());
                        let url =
                            NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
                                path_bytes,
                                *is_directory,
                                None,
                            );

                        // Resolve drag images lazily via `imageComponentsProvider` (Apple's
                        // recommendation for large item counts), and by file *type* rather than
                        // `iconForFile:`, which can synchronously hit LaunchServices, network
                        // mounts, or iCloud for every selected path and beachball drag startup.
                        let is_directory = *is_directory;
                        let extension = path
                            .extension()
                            .and_then(|extension| extension.to_str())
                            .map(String::from);
                        add_dragging_item(
                            dragging_items,
                            ProtocolObject::from_ref(&*url),
                            frame,
                            move || {
                                if is_directory {
                                    UTTypeFolder.retain()
                                } else {
                                    extension
                                        .as_ref()
                                        .and_then(|extension| {
                                            UTType::typeWithFilenameExtension(&NSString::from_str(
                                                extension,
                                            ))
                                        })
                                        .unwrap_or_else(|| UTTypeData.retain())
                                }
                            },
                        );
                    }
                }
                ExternalDragPayload::Text(text) => {
                    add_dragging_item(dragging_items, &text_drag_writer(text), frame, || {
                        UTTypePlainText.retain()
                    });
                }
            }

            let count: NSUInteger = msg_send![dragging_items, count];
            if count == 0 {
                log::warn!("start_external_drag declined: no dragging items");
                return false;
            }

            crate::fast::composition::clear_pointer_capture(&self.0);
            let source = ExternalDragSource::begin(&self.0, MainThreadMarker::new_unchecked());
            let session: *mut AnyObject = msg_send![
                native_view,
                beginDraggingSessionWithItems: dragging_items,
                event: event,
                source: &*source
            ];

            let started = !session.is_null();
            if started {
                self.0.lock().synthetic_drag_counter += 1;
            } else {
                source.abandon();
            }
            log::debug!(
                "start_external_drag completed: started={}, item_count={}",
                started,
                count
            );
            started
        }
    }

    fn play_system_bell(&self) {
        NSBeep()
    }

    fn render_to_image(&self, scene: &gpui::Scene, scale: f32) -> Result<image::RgbaImage> {
        let mut this = self.0.lock();
        let was_occlusion_parked = this.drawable_parking.is_occlusion_parked();
        let was_idle_parked = this.drawable_parking.is_idle_parked();
        this.unpark_drawables();
        let image = snapshot::render_scene_to_image(&mut this.renderer, scene, scale);
        if was_occlusion_parked {
            this.park_drawables();
        } else if was_idle_parked {
            this.park_idle_drawables();
        }
        image
    }

    fn render_to_float_image(
        &self,
        scene: &gpui::Scene,
        scale: f32,
    ) -> Result<image::Rgba32FImage> {
        let mut this = self.0.lock();
        let was_occlusion_parked = this.drawable_parking.is_occlusion_parked();
        let was_idle_parked = this.drawable_parking.is_idle_parked();
        this.unpark_drawables();
        let image = snapshot::render_scene_to_float_image(&mut this.renderer, scene, scale);
        if was_occlusion_parked {
            this.park_drawables();
        } else if was_idle_parked {
            this.park_idle_drawables();
        }
        image
    }

    fn a11y_init(&self, callbacks: gpui::A11yCallbacks) {
        let mut lock = self.0.lock();
        let is_focused =
            lock.native_window().isKeyWindow() && native_views::gpui_view_is_focused(&lock);
        let adapter = unsafe {
            accesskit_macos::Adapter::new(
                lock.native_view.as_ptr().cast(),
                is_focused,
                A11yActionHandler(callbacks.action),
            )
        };
        lock.accesskit_adapter = Some(Rc::new(RefCell::new(A11yAdapter {
            adapter,
            activation_handler: A11yActivationHandler {
                callback: callbacks.activation,
            },
        })));
    }

    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        queue_a11y_tree_update(&self.0, tree_update);
    }

    fn a11y_update_window_bounds(&self) {}
}

fn finite_point(point: NSPoint) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn finite_rect(rect: NSRect) -> bool {
    rect.origin.x.is_finite()
        && rect.origin.y.is_finite()
        && rect.size.width.is_finite()
        && rect.size.height.is_finite()
        && rect.size.width >= 0.
        && rect.size.height >= 0.
}

struct A11yAdapter {
    adapter: accesskit_macos::Adapter,
    activation_handler: A11yActivationHandler,
}

fn queue_a11y_tree_update(
    window_state: &Rc<Mutex<MacWindowState>>,
    tree_update: accesskit::TreeUpdate,
) {
    {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) || lock.accesskit_adapter.is_none() {
            return;
        }
        lock.pending_a11y_updates.push_back(tree_update);
    }
    drain_a11y_pending(window_state);
}

fn queue_a11y_focus_update(window_state: &Rc<Mutex<MacWindowState>>, is_focused: bool) {
    {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) || lock.accesskit_adapter.is_none() {
            return;
        }
        lock.pending_a11y_focus = Some(is_focused);
    }
    drain_a11y_pending(window_state);
}

fn drain_a11y_pending(window_state: &Rc<Mutex<MacWindowState>>) {
    loop {
        let a11y = {
            let lock = window_state.lock();
            if lock.closed.load(Ordering::Acquire) {
                return;
            }
            if lock.pending_a11y_updates.is_empty() && lock.pending_a11y_focus.is_none() {
                return;
            }
            lock.accesskit_adapter.clone()
        };
        let Some(a11y) = a11y else {
            return;
        };
        let Ok(mut state) = a11y.try_borrow_mut() else {
            return;
        };
        let (next_update, next_focus) = {
            let mut lock = window_state.lock();
            if lock.closed.load(Ordering::Acquire) {
                return;
            }
            if let Some(update) = lock.pending_a11y_updates.pop_front() {
                (Some(update), None)
            } else if let Some(focus) = lock.pending_a11y_focus.take() {
                (None, Some(focus))
            } else {
                return;
            }
        };
        let events = if let Some(update) = next_update {
            state.adapter.update_if_active(|| update)
        } else if let Some(focus) = next_focus {
            state.adapter.update_view_focus_state(focus)
        } else {
            None
        };
        drop(state);
        if let Some(events) = events {
            events.raise();
        }
    }
}

fn window_a11y(this: &AnyObject) -> Option<(Rc<Mutex<MacWindowState>>, Rc<RefCell<A11yAdapter>>)> {
    let window_state = unsafe { window_state_if_set(this)? };
    let lock = window_state.try_lock()?;
    if lock.closed.load(Ordering::Acquire) {
        return None;
    }
    let a11y = lock.accesskit_adapter.clone()?;
    drop(lock);
    Some((window_state, a11y))
}

extern "C" fn accessibility_children(this: &AnyObject, _: Sel) -> *mut AnyObject {
    if let Some((window_state, a11y)) = window_a11y(this) {
        let result = a11y.try_borrow_mut().ok().map(|mut state| {
            let state = &mut *state;
            state
                .adapter
                .view_children(&mut state.activation_handler)
                .cast()
        });
        if let Some(result) = result {
            drain_a11y_pending(&window_state);
            return result;
        }
    }
    unsafe { msg_send![super(this, class!(NSView)), accessibilityChildren] }
}

extern "C" fn accessibility_focused_ui_element(this: &AnyObject, _: Sel) -> *mut AnyObject {
    if let Some((window_state, a11y)) = window_a11y(this) {
        let result = a11y.try_borrow_mut().ok().map(|mut state| {
            let state = &mut *state;
            state.adapter.focus(&mut state.activation_handler).cast()
        });
        if let Some(result) = result {
            drain_a11y_pending(&window_state);
            return result;
        }
    }
    unsafe { msg_send![super(this, class!(NSView)), accessibilityFocusedUIElement] }
}

extern "C" fn accessibility_hit_test(this: &AnyObject, _: Sel, point: NSPoint) -> *mut AnyObject {
    if let Some((window_state, a11y)) = window_a11y(this) {
        let result = a11y.try_borrow_mut().ok().map(|mut state| {
            let state = &mut *state;
            let point = accesskit_macos::NSPoint::new(point.x, point.y);
            state
                .adapter
                .hit_test(point, &mut state.activation_handler)
                .cast()
        });
        if let Some(result) = result {
            drain_a11y_pending(&window_state);
            return result;
        }
    }
    unsafe { msg_send![super(this, class!(NSView)), accessibilityHitTest: point] }
}

struct A11yActivationHandler {
    callback: Box<dyn Fn() -> Option<accesskit::TreeUpdate> + Send + 'static>,
}

impl accesskit::ActivationHandler for A11yActivationHandler {
    fn request_initial_tree(&mut self) -> Option<accesskit::TreeUpdate> {
        (self.callback)()
    }
}

struct A11yActionHandler(Box<dyn Fn(accesskit::ActionRequest) + Send + 'static>);

impl accesskit::ActionHandler for A11yActionHandler {
    fn do_action(&mut self, request: accesskit::ActionRequest) {
        (self.0)(request);
    }
}

impl rwh::HasWindowHandle for MacWindow {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        // SAFETY: The AppKitWindowHandle is a wrapper around a pointer to an NSView
        unsafe {
            Ok(rwh::WindowHandle::borrow_raw(rwh::RawWindowHandle::AppKit(
                rwh::AppKitWindowHandle::new(self.0.lock().native_view.cast()),
            )))
        }
    }
}

impl rwh::HasDisplayHandle for MacWindow {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        Ok(rwh::DisplayHandle::appkit())
    }
}

fn backdrop_looks_key_window(window: &NSWindow) -> bool {
    window.isKeyWindow() || key_appearance::forces(window)
}

fn sync_effect_backings(state: &mut MacWindowState, looks_key: bool) {
    visual_effect::EffectHost::sync_or_defer_backings(
        state.visual_effects.as_ref(),
        &mut state.effect_backings_stale,
        looks_key,
    );
}

fn restore_visual_effects(
    window_state: &Mutex<MacWindowState>,
    effects: Option<visual_effect::EffectHost>,
) {
    let mut lock = window_state.lock();
    let looks_key = backdrop_looks_key_window(lock.native_window());
    let state = &mut *lock;
    state.visual_effects = effects;
    visual_effect::EffectHost::flush_deferred_backings(
        state.visual_effects.as_ref(),
        &mut state.effect_backings_stale,
        looks_key,
    );
}

fn after_window_callbacks(
    window_state: &Rc<Mutex<MacWindowState>>,
    action: impl FnOnce(&Rc<Mutex<MacWindowState>>) + 'static,
) {
    let weak = Rc::downgrade(window_state);
    let lock = window_state.lock();
    let closed = lock.closed.clone();
    lock.foreground_executor
        .spawn(async move {
            layout_writes::after_callbacks().await;
            if let Some(state) = weak.upgrade()
                && !closed.load(Ordering::Acquire)
            {
                action(&state);
            }
        })
        .detach();
}

fn apply_title(window_state: &Rc<Mutex<MacWindowState>>, title: &str) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let window = window_state.lock().native_window;
        let title = ns_string(title);
        let _: () = msg_send![app, changeWindowsItem:window, title:title, filename:false];
        let _: () = msg_send![window, setTitle: title];
    }
    place_traffic_lights(window_state);
}

fn apply_edited(window_state: &Rc<Mutex<MacWindowState>>, edited: bool) {
    unsafe {
        let window = window_state.lock().native_window;
        let _: () = msg_send![window, setDocumentEdited: edited.to_objc()];
    }
    place_traffic_lights(window_state);
}

fn apply_document_path(window_state: &Rc<Mutex<MacWindowState>>, filename: &str) {
    unsafe {
        let window = window_state.lock().native_window;
        let filename = ns_string(filename);
        let _: () = msg_send![window, setRepresentedFilename: filename];
    }
    place_traffic_lights(window_state);
}

fn apply_background_appearance(window_state: &Rc<Mutex<MacWindowState>>) {
    if layout_writes::in_layout_or_display_callback() {
        after_window_callbacks(window_state, apply_background_appearance);
        return;
    }
    let (opaque, native_window, content_view, removed_blur_view, adds_blur_view) = {
        let mut this = window_state.as_ref().lock();
        let opaque = this.background_appearance == WindowBackgroundAppearance::Opaque;
        let blurred = this.background_appearance == WindowBackgroundAppearance::Blurred;
        let removed_blur_view = this.blurred_view.take_if(|_| !blurred);
        let adds_blur_view = blurred && this.blurred_view.is_none();
        (
            opaque,
            this.native_window,
            this.host_view(),
            removed_blur_view,
            adds_blur_view,
        )
    };
    unsafe {
        let _: () = msg_send![native_window, setOpaque: opaque.to_objc()];
        let background_color = if opaque {
            NSColor::colorWithSRGBRed_green_blue_alpha(0f64, 0f64, 0f64, 1f64)
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(0f64, 0f64, 0f64, 0.0001)
        };
        let _: () = msg_send![native_window, setBackgroundColor: &*background_color];
    }
    update_backdrop(window_state);
    unsafe {
        if let Some(blur_view) = removed_blur_view {
            blur_view.removeFromSuperview();
        }
        if let Some(content_view) = content_view.filter(|_| adds_blur_view) {
            let frame = content_view.bounds();
            let blur_view: *mut AnyObject = msg_send![BLURRED_VIEW_CLASS, alloc];
            let blur_view: *mut AnyObject = msg_send![blur_view, initWithFrame: frame];
            if let Some(blur_view) = Retained::from_raw(blur_view.cast::<NSView>()) {
                blur_view.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewWidthSizable
                        | NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                content_view.addSubview_positioned_relativeTo(
                    &blur_view,
                    NSWindowOrderingMode::Below,
                    None,
                );
                let stale = window_state.lock().blurred_view.replace(blur_view);
                if let Some(stale) = stale {
                    stale.removeFromSuperview();
                }
            }
        }
    }
}

fn update_backdrop(window_state: &Rc<Mutex<MacWindowState>>) {
    if layout_writes::in_layout_or_display_callback() {
        after_window_callbacks(window_state, update_backdrop);
        return;
    }
    let (host, backdrop, spec, gradients, scale_factor, is_key, keeps_key, fullscreen) = {
        let mut lock = window_state.lock();
        let liquid = lock.background_appearance == WindowBackgroundAppearance::LiquidGlass;
        let backdrop = lock.backdrop.take();
        let window = lock.native_window();
        (
            lock.host_view().filter(|_| liquid),
            backdrop,
            lock.backdrop_spec,
            lock.backdrop_gradients,
            f64::from(lock.scale_factor()),
            backdrop_looks_key_window(window),
            key_appearance::forces(window),
            lock.uses_fullscreen_backdrop(),
        )
    };
    let backdrop = match host {
        Some(host) => {
            let mut backdrop = backdrop.unwrap_or_else(|| backdrop::Backdrop::new(&host));
            backdrop.set_keeps_key(keeps_key);
            backdrop.update(
                &host,
                spec.as_ref(),
                &gradients,
                scale_factor,
                is_key,
                fullscreen,
            );
            Some(backdrop)
        }
        None => {
            if let Some(backdrop) = backdrop {
                backdrop.remove();
            }
            None
        }
    };
    let stale = std::mem::replace(&mut window_state.lock().backdrop, backdrop);
    if let Some(stale) = stale {
        stale.remove();
    }
}

fn sync_fullscreen_backdrop(window_state: &Rc<Mutex<MacWindowState>>) {
    let needs_update = {
        let mut lock = window_state.lock();
        let looks_key = backdrop_looks_key_window(lock.native_window());
        let fullscreen = lock.uses_fullscreen_backdrop();
        sync_effect_backings(&mut lock, looks_key);
        lock.backdrop
            .as_ref()
            .is_some_and(|backdrop| backdrop.is_fullscreen() != fullscreen)
    };
    if needs_update {
        update_backdrop(window_state);
    }
}

fn get_scale_factor(native_window: *mut AnyObject) -> f32 {
    let factor = unsafe {
        let screen: *mut AnyObject = msg_send![native_window, screen];
        if screen.is_null() {
            return 2.0;
        }
        (&*screen.cast::<NSScreen>()).backingScaleFactor() as f32
    };

    // We are not certain what triggers this, but it seems that sometimes
    // this method would return 0 (https://github.com/zed-industries/zed/issues/6412)
    // It seems most likely that this would happen if the window has no screen
    // (if it is off-screen), though we'd expect to see viewDidChangeBackingProperties before
    // it was rendered for real.
    // Regardless, attempt to avoid the issue here.
    if factor == 0.0 { 2. } else { factor }
}

/// Returns whether `window` is one of GPUI's managed windows.
fn current_modifiers() -> Modifiers {
    unsafe {
        let modifiers: NSEventModifierFlags = msg_send![class!(NSEvent), modifierFlags];

        let control = modifiers.contains(NSEventModifierFlags::Control);
        let alt = modifiers.contains(NSEventModifierFlags::Option);
        let shift = modifiers.contains(NSEventModifierFlags::Shift);
        let command = modifiers.contains(NSEventModifierFlags::Command);
        let function = modifiers.contains(NSEventModifierFlags::Function);

        Modifiers {
            control,
            alt,
            shift,
            platform: command,
            function,
        }
    }
}

fn current_capslock() -> Capslock {
    unsafe {
        let modifiers: NSEventModifierFlags = msg_send![class!(NSEvent), modifierFlags];

        Capslock {
            on: modifiers.contains(NSEventModifierFlags::CapsLock),
        }
    }
}

pub(crate) unsafe fn is_gpui_window(window: *mut AnyObject) -> bool {
    unsafe {
        msg_send![window, isKindOfClass: WINDOW_CLASS]
            || msg_send![window, isKindOfClass: PANEL_CLASS]
    }
}

unsafe fn window_state_of(window: *mut AnyObject) -> Option<Rc<Mutex<MacWindowState>>> {
    if window.is_null() {
        return None;
    }
    unsafe {
        if is_gpui_window(window) {
            window_state_if_set(&*window)
        } else {
            hosted::window_state(window)
        }
    }
}

unsafe fn normal_window_state(window: *mut AnyObject) -> Option<Rc<Mutex<MacWindowState>>> {
    if window.is_null() {
        return None;
    }
    unsafe {
        if msg_send![window, isKindOfClass: WINDOW_CLASS] {
            window_state_if_set(&*window)
        } else {
            hosted::window_state(window)
        }
    }
}

#[cfg(feature = "test-support")]
fn test_window_state(window: &dyn PlatformWindow) -> Result<Rc<Mutex<MacWindowState>>> {
    let handle = window
        .window_handle()
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    let rwh::RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        anyhow::bail!("a GPUI window has an AppKit view");
    };
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<AnyObject>() };
    Ok(unsafe { get_window_state(view) })
}

#[cfg(feature = "test-support")]
pub struct DrawableFetchHold(frame_drawable::FetchGate);

#[cfg(feature = "test-support")]
impl Drop for DrawableFetchHold {
    fn drop(&mut self) {
        self.0.release();
    }
}

#[cfg(feature = "test-support")]
pub(crate) fn hold_drawable_fetches(window: &dyn PlatformWindow) -> Result<DrawableFetchHold> {
    Ok(DrawableFetchHold(
        test_window_state(window)?
            .lock()
            .drawable_acquisition
            .hold_fetches(),
    ))
}

#[cfg(feature = "test-support")]
pub(crate) fn refuse_display_links(window: &dyn PlatformWindow) -> Result<()> {
    let state = test_window_state(window)?;
    let mut lock = state.lock();
    lock.refuses_display_links = true;
    lock.stop_display_link();
    Ok(())
}

#[cfg(feature = "test-support")]
pub(crate) fn switch_off_frame_fallback(window: &dyn PlatformWindow) -> Result<()> {
    test_window_state(window)?.lock().frame_fallback_off = true;
    Ok(())
}

#[cfg(feature = "test-support")]
pub(crate) fn frame_fallback_served(window: &dyn PlatformWindow) -> Result<u32> {
    Ok(test_window_state(window)?.lock().frame_fallback_served)
}

#[cfg(feature = "test-support")]
pub(crate) fn wait_for_drawable(window: &dyn PlatformWindow) -> Result<()> {
    const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(30);
    let state = test_window_state(window)?;
    let state = state.lock();
    let frame_drawable::Fetch::Layer(layer) = frame_drawable::layer_to_fetch(&state) else {
        return Ok(());
    };
    let layer = layer.retain();
    match state
        .drawable_acquisition
        .wait_for_fetch(&layer, std::time::Instant::now() + HANG_GUARD)
    {
        Some(true) => Ok(()),
        Some(false) => anyhow::bail!("the layer gave no drawable"),
        None => anyhow::bail!("the drawable fetch never finished"),
    }
}

#[cfg(feature = "test-support")]
pub(crate) fn stall_gpu_queue(window: &dyn PlatformWindow) -> Result<renderer::GpuQueueStall> {
    test_window_state(window)?.lock().renderer.stall_gpu_queue()
}

#[cfg(feature = "test-support")]
pub(crate) fn wait_for_last_frame(window: &dyn PlatformWindow) -> Result<()> {
    let frame = test_window_state(window)?
        .lock()
        .renderer
        .take_last_command_buffer()
        .ok_or_else(|| anyhow::anyhow!("the window did not submit a Metal frame"))?;
    renderer::wait_until_rendered(&frame)
}

#[inline]
unsafe fn window_state_ivar_ptr(object: &AnyObject) -> *mut *mut c_void {
    unsafe {
        let cls = object.class() as *const AnyClass;
        let offset = if ptr::eq(cls, VIEW_CLASS) {
            VIEW_STATE_IVAR_OFFSET
        } else if ptr::eq(cls, WINDOW_CLASS) {
            WINDOW_STATE_IVAR_OFFSET
        } else if ptr::eq(cls, PANEL_CLASS) {
            PANEL_STATE_IVAR_OFFSET
        } else {
            return object
                .class()
                .instance_variable(WINDOW_STATE_IVAR)
                .expect("GPUI window state ivar")
                .load_ptr::<*mut c_void>(object);
        };
        (object as *const AnyObject as *mut u8)
            .byte_offset(offset)
            .cast::<*mut c_void>()
    }
}

pub(crate) unsafe fn get_window_state(object: &AnyObject) -> Rc<Mutex<MacWindowState>> {
    unsafe {
        let raw = *window_state_ivar_ptr(object);
        let rc1 = Rc::from_raw(raw as *mut Mutex<MacWindowState>);
        let rc2 = rc1.clone();
        mem::forget(rc1);
        rc2
    }
}

unsafe fn window_state_if_set(object: &AnyObject) -> Option<Rc<Mutex<MacWindowState>>> {
    unsafe {
        let raw = *window_state_ivar_ptr(object);
        if raw.is_null() {
            return None;
        }
        let state = Rc::from_raw(raw as *mut Mutex<MacWindowState>);
        let clone = state.clone();
        mem::forget(state);
        Some(clone)
    }
}

pub(crate) unsafe fn drop_window_state(object: &AnyObject) {
    unsafe {
        let slot = window_state_ivar_ptr(object);
        let raw = *slot;
        *slot = ptr::null_mut();
        if !raw.is_null() {
            drop(Rc::from_raw(raw as *mut Mutex<MacWindowState>));
        }
    }
}

extern "C" fn yes(_: &AnyObject, _: Sel) -> Bool {
    Bool::YES
}

extern "C" fn dealloc_window(this: &AnyObject, _: Sel) {
    unsafe {
        drop_window_state(this);
        let _: () = msg_send![super(this, class!(NSWindow)), dealloc];
    }
}

extern "C" fn dealloc_view(this: &AnyObject, _: Sel) {
    unsafe {
        drop_window_state(this);
        let _: () = msg_send![super(this, class!(NSView)), dealloc];
    }
}

fn add_mouse_tracking_area(native_view: &NSView) {
    let options = NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        // Track even when another application is active so visible
        // windows can respond to hover without being focused.
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::InVisibleRect;

    // SAFETY: NSView provides the tracking-event callbacks, and the owner is
    // the same view that retains the tracking area. No user info is supplied.
    let tracking_area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            NSRect::ZERO,
            options,
            Some(native_view),
            None,
        )
    };
    native_view.addTrackingArea(&tracking_area);
}

/// # Safety
///
/// Must be called on the AppKit main thread.
pub(crate) unsafe fn native_cursor(style: CursorStyle) -> *mut AnyObject {
    // SAFETY: Each selector is an `NSCursor` class method returning a cursor.
    unsafe {
        match style {
            CursorStyle::Arrow => msg_send![class!(NSCursor), arrowCursor],
            CursorStyle::IBeam => msg_send![class!(NSCursor), IBeamCursor],
            CursorStyle::Crosshair => msg_send![class!(NSCursor), crosshairCursor],
            CursorStyle::ClosedHand => msg_send![class!(NSCursor), closedHandCursor],
            CursorStyle::OpenHand => msg_send![class!(NSCursor), openHandCursor],
            CursorStyle::PointingHand => msg_send![class!(NSCursor), pointingHandCursor],
            CursorStyle::ResizeLeftRight => msg_send![class!(NSCursor), resizeLeftRightCursor],
            CursorStyle::ResizeUpDown => msg_send![class!(NSCursor), resizeUpDownCursor],
            CursorStyle::ResizeLeft => msg_send![class!(NSCursor), resizeLeftCursor],
            CursorStyle::ResizeRight => msg_send![class!(NSCursor), resizeRightCursor],
            CursorStyle::ResizeColumn => msg_send![class!(NSCursor), resizeLeftRightCursor],
            CursorStyle::ResizeRow => msg_send![class!(NSCursor), resizeUpDownCursor],
            CursorStyle::ResizeUp => msg_send![class!(NSCursor), resizeUpCursor],
            CursorStyle::ResizeDown => msg_send![class!(NSCursor), resizeDownCursor],

            // Undocumented, private class methods:
            // https://stackoverflow.com/questions/27242353/cocoa-predefined-resize-mouse-cursor
            CursorStyle::ResizeUpLeftDownRight => {
                msg_send![class!(NSCursor), _windowResizeNorthWestSouthEastCursor]
            }
            CursorStyle::ResizeUpRightDownLeft => {
                msg_send![class!(NSCursor), _windowResizeNorthEastSouthWestCursor]
            }

            CursorStyle::IBeamCursorForVerticalLayout => {
                msg_send![class!(NSCursor), IBeamCursorForVerticalLayout]
            }
            CursorStyle::OperationNotAllowed => {
                msg_send![class!(NSCursor), operationNotAllowedCursor]
            }
            CursorStyle::DragLink => msg_send![class!(NSCursor), dragLinkCursor],
            CursorStyle::DragCopy => msg_send![class!(NSCursor), dragCopyCursor],
            CursorStyle::ContextualMenu => msg_send![class!(NSCursor), contextualMenuCursor],
        }
    }
}

extern "C" fn reset_cursor_rects(this: &AnyObject, _: Sel) {
    // SAFETY: AppKit invokes cursor-rect updates on the main thread for GPUIView instances,
    // whose WINDOW_STATE_IVAR is initialized when the view is created. The cursor registered
    // below is a valid NSCursor.
    unsafe {
        let _: () = msg_send![super(this, class!(NSView)), resetCursorRects];

        let window_state = get_window_state(this);
        let cursor_style = {
            let lock = window_state.lock();
            if native_views::native_view_sets_cursor(&lock) {
                return;
            }
            lock.cursor_style
        };

        let cursor = native_cursor(cursor_style);

        let bounds = crate::fast::composition::cursor_rect(&window_state, msg_send![this, bounds]);
        let _: () = msg_send![this, addCursorRect: bounds, cursor: cursor];
    }
}

extern "C" fn handle_key_equivalent(
    this: &AnyObject,
    _: Sel,
    native_event: *mut AnyObject,
) -> Bool {
    if native_views::is_routing_key_equivalent(&unsafe { get_window_state(this) }) {
        return Bool::NO;
    }
    let handled = handle_key_event(this, native_event, true);
    if handled.as_bool() {
        let window_state = unsafe { get_window_state(this) };
        window_state.lock().last_key_equivalent = None;
    }
    handled
}

extern "C" fn handle_key_down(this: &AnyObject, _: Sel, native_event: *mut AnyObject) {
    handle_key_event(this, native_event, false);
}

extern "C" fn handle_key_up(this: &AnyObject, _: Sel, native_event: *mut AnyObject) {
    handle_key_event(this, native_event, false);
}

// Things to test if you're modifying this method:
//  U.S. layout:
//   - The IME consumes characters like 'j' and 'k', which makes paging through `less` in
//     the terminal behave incorrectly by default. This behavior should be patched by our
//     IME integration
//   - `alt-t` should open the tasks menu
//   - In vim mode, this keybinding should work:
//     ```
//        {
//          "context": "Editor && vim_mode == insert",
//          "bindings": {"j j": "vim::NormalBefore"}
//        }
//     ```
//     and typing 'j k' in insert mode with this keybinding should insert the two characters
//  Brazilian layout:
//   - `" space` should create an unmarked quote
//   - `" backspace` should delete the marked quote
//   - `" "`should create an unmarked quote and a second marked quote
//   - `" up` should insert a quote, unmark it, and move up one line
//   - `" cmd-down` should insert a quote, unmark it, and move to the end of the file
//   - `cmd-ctrl-space` and clicking on an emoji should type it
//  Czech (QWERTY) layout:
//   - in vim mode `option-4`  should go to end of line (same as $)
//  Japanese (Romaji) layout:
//   - type `a i left down up enter enter` should create an unmarked text "愛"
//   - In vim mode with `jj` bound to `vim::NormalBefore` in insert mode, typing 'j i' with
//     Japanese IME should produce "じ" (ji), not "jい"

thread_local! {
    static CACHED_IME_ACTIVE: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) fn invalidate_ime_input_source_cache() {
    CACHED_IME_ACTIVE.with(|cache| cache.set(None));
}

unsafe fn is_ime_input_source_active() -> bool {
    if let Some(active) = CACHED_IME_ACTIVE.with(Cell::get) {
        return active;
    }
    let active = unsafe {
        let source = TISCopyCurrentKeyboardInputSource();
        if source.is_null() {
            false
        } else {
            let source_type =
                TISGetInputSourceProperty(source, kTISPropertyInputSourceType as *const c_void);
            let is_input_mode = !source_type.is_null()
                && CFEqual(
                    source_type as CFTypeRef,
                    kTISTypeKeyboardInputMode as CFTypeRef,
                ) != 0;

            let is_ascii = TISGetInputSourceProperty(
                source,
                kTISPropertyInputSourceIsASCIICapable as *const c_void,
            );
            let is_ascii_capable =
                !is_ascii.is_null() && CFBooleanGetValue(is_ascii as CFBooleanRef);

            CFRelease(source as CFTypeRef);

            is_input_mode && !is_ascii_capable
        }
    };
    CACHED_IME_ACTIVE.with(|cache| cache.set(Some(active)));
    active
}

unsafe fn holds_keyboard_input(view: &AnyObject) -> bool {
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return true;
        }
        let first_responder: *mut AnyObject = msg_send![window, firstResponder];
        ptr::eq(first_responder, view)
    }
}

extern "C" fn handle_key_event(
    this: &AnyObject,
    native_event: *mut AnyObject,
    key_equivalent: bool,
) -> Bool {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();

    let view_frame = lock.view_frame();
    let event = unsafe { platform_input_from_native(native_event, Some(view_frame)) };

    let Some(event) = event else {
        return Bool::NO;
    };

    let run_callback = |event: PlatformInput| -> Bool {
        let mut callback = window_state.as_ref().lock().event_callback.take();
        let handled: Bool = if let Some(callback) = callback.as_mut() {
            (!callback(event).propagate).to_objc()
        } else {
            Bool::NO
        };
        window_state.as_ref().lock().event_callback = callback;
        handled
    };

    match event {
        PlatformInput::KeyDown(key_down_event) => {
            // For certain keystrokes, macOS will first dispatch a "key equivalent" event.
            // If that event isn't handled, it will then dispatch a "key down" event. GPUI
            // makes no distinction between these two types of events, so we need to ignore
            // the "key down" event if we've already just processed its "key equivalent" version.
            if key_equivalent {
                lock.last_key_equivalent = Some(SeenKeyEquivalent {
                    key_down: key_down_event.clone(),
                    event: native_event as usize,
                    asked_input_method: false,
                });
            } else if let Some(seen) = lock.last_key_equivalent.take()
                && seen.event == native_event as usize
                && seen.key_down == key_down_event
            {
                let modifiers = key_down_event.keystroke.modifiers;
                if modifiers.platform || modifiers.control || seen.asked_input_method {
                    return Bool::NO;
                }
                lock.keystroke_for_do_command = DoCommandKeystroke::LeftToCommands;
                lock.do_command_handled.take();
                drop(lock);
                let handled: Bool = unsafe {
                    let input_context: *mut AnyObject = msg_send![this, inputContext];
                    if input_context.is_null() {
                        Bool::NO
                    } else {
                        msg_send![input_context, handleEvent: native_event]
                    }
                };
                let mut lock = window_state.as_ref().lock();
                lock.keystroke_for_do_command = DoCommandKeystroke::Idle;
                return lock.do_command_handled.take().map_or(handled, Bool::new);
            }

            drop(lock);

            if key_equivalent && !unsafe { holds_keyboard_input(this) } {
                let window: *mut AnyObject = unsafe { msg_send![this, window] };
                let a_native_view_has_input = !window.is_null()
                    && unsafe {
                        native_views::native_view_with_keyboard_input(&window_state, &*window)
                    }
                    .is_some();
                if a_native_view_has_input {
                    return Bool::NO;
                }
                return run_callback(PlatformInput::KeyDown(key_down_event));
            }

            let is_composing =
                with_input_handler(this, |input_handler| input_handler.marked_text_range())
                    .flatten()
                    .is_some();

            // If we're composing, send the key to the input handler first;
            // otherwise we only send to the input handler if we don't have a matching binding.
            // The input handler may call `do_command_by_selector` if it doesn't know how to handle
            // a key. If it does so, it will return YES so we won't send the key twice.
            // We also do this for non-printing keys (like arrow keys and escape) as the IME menu
            // may need them even if there is no marked text;
            // however we skip keys with control or the input handler adds control-characters to the buffer.
            // and keys with function, as the input handler swallows them.
            // and keys with platform (Cmd), so that Cmd+key events (e.g. Cmd+`) are not
            // consumed by the IME on non-QWERTY / dead-key layouts.
            // We also send printable keys to the IME first when an IME input source (e.g. Japanese,
            // Korean, Chinese) is active and the input handler accepts text input. This prevents
            // multi-stroke keybindings like `jj` from intercepting keys that the IME should compose
            // (e.g. typing 'ji' should produce 'じ', not 'jい'). If the IME doesn't handle the key,
            // it calls `doCommandBySelector:` which routes it back to keybinding matching.
            let key = &key_down_event.keystroke;
            let printable = crate::fast::ime_key::printable(key);
            let query = |f: fn(&mut PlatformInputHandler) -> bool| {
                with_input_handler(this, f).unwrap_or(false)
            };
            let is_ime_printable_key = printable
                && (key.modifiers.alt || !is_composing && unsafe { is_ime_input_source_active() })
                && crate::fast::ime_key::ime_sees_key_first(
                    key,
                    is_composing,
                    || query(PlatformInputHandler::query_accepts_focused_text_input),
                    || {
                        run_callback(PlatformInput::KeySequenceInterrupted);
                    },
                    || query(PlatformInputHandler::query_prefers_ime_for_printable_keys),
                );

            let owned_by_composition = is_composing
                && !key_down_event.keystroke.modifiers.platform
                && !key_down_event.keystroke.modifiers.control;
            if is_composing
                || is_ime_printable_key
                || (key_down_event.keystroke.key_char.is_none()
                    && !key_down_event.keystroke.modifiers.control
                    && !key_down_event.keystroke.modifiers.function
                    && !key_down_event.keystroke.modifiers.platform)
            {
                {
                    let mut lock = window_state.as_ref().lock();
                    if key_equivalent && let Some(seen) = lock.last_key_equivalent.as_mut() {
                        seen.asked_input_method = true;
                    }
                    lock.keystroke_for_do_command = if owned_by_composition {
                        DoCommandKeystroke::Composing
                    } else {
                        DoCommandKeystroke::Pending(key_down_event.clone())
                    };
                    crate::fast::marked_text::begin_key(is_composing);
                    lock.do_command_handled.take();
                    drop(lock);
                }

                let handled: Bool = unsafe {
                    let input_context: *mut AnyObject = msg_send![this, inputContext];
                    if input_context.is_null() {
                        Bool::NO
                    } else {
                        msg_send![input_context, handleEvent: native_event]
                    }
                };
                window_state.as_ref().lock().keystroke_for_do_command = DoCommandKeystroke::Idle;
                if let Some(handled) = window_state.as_ref().lock().do_command_handled.take() {
                    return handled.to_objc();
                } else if handled == Bool::YES || owned_by_composition {
                    return Bool::YES;
                }

                let handled = run_callback(PlatformInput::KeyDown(key_down_event));
                return handled;
            }

            let handled = run_callback(PlatformInput::KeyDown(key_down_event.clone()));
            if handled == Bool::YES {
                return Bool::YES;
            }

            if key_down_event.is_held
                && let Some(key_char) = key_down_event.keystroke.key_char.as_ref()
            {
                let handled = with_input_handler(this, |input_handler| {
                    if !input_handler.apple_press_and_hold_enabled() {
                        input_handler.replace_text_in_range(None, key_char);
                        return Bool::YES;
                    }
                    Bool::NO
                });
                if handled == Some(Bool::YES) {
                    return Bool::YES;
                }
            }

            // Don't send key equivalents to the input handler if there are key modifiers other
            // than Function key, or macOS shortcuts like cmd-` will stop working.
            if key_equivalent && key_down_event.keystroke.modifiers != Modifiers::function() {
                return Bool::NO;
            }

            unsafe {
                let input_context: *mut AnyObject = msg_send![this, inputContext];
                if input_context.is_null() {
                    Bool::NO
                } else {
                    msg_send![input_context, handleEvent: native_event]
                }
            }
        }

        PlatformInput::KeyUp(_) => {
            drop(lock);
            run_callback(event)
        }

        _ => Bool::NO,
    }
}

pub(crate) extern "C" fn handle_view_event(this: &AnyObject, _: Sel, native_event: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    if crate::fast::composition::follow_handed_window_move(&window_state, native_event) {
        return;
    }
    let weak_window_state = Rc::downgrade(&window_state);
    let mut lock = window_state.as_ref().lock();
    if crate::fast::composition::native_event_observed(&lock, native_event) {
        return;
    }
    let view_frame = lock.view_frame();
    let native_event_type: NSEventType = unsafe { msg_send![native_event, type] };
    match native_event_type {
        NSEventType::LeftMouseDown => {
            // AppKit owns `native_event` for the callback; retain it so the drag session can still
            // be started later, once the pointer leaves the window.
            lock.last_left_mouse_down_event = unsafe { Retained::retain(native_event) };
        }
        NSEventType::LeftMouseUp => {
            lock.last_left_mouse_down_event = None;
        }
        _ => {}
    }
    let event = unsafe {
        platform_input_with_gesture_phase(native_event, native_event_type, Some(view_frame))
    };

    if let Some((mut event, gesture_phase)) = event {
        // AppKit unhides the cursor on the next mouse movement; mirror that here.
        if matches!(
            event,
            PlatformInput::MouseMove(_)
                | PlatformInput::MouseDown(_)
                | PlatformInput::MouseUp(_)
                | PlatformInput::MousePressure(_)
                | PlatformInput::MouseExited(_)
                | PlatformInput::Scroll(_)
                | PlatformInput::Pinch(_)
        ) {
            lock.cursor_visible.store(true, Ordering::Relaxed);
        }

        match &mut event {
            PlatformInput::MouseDown(
                event @ MouseDownEvent {
                    button: MouseButton::Left,
                    modifiers: Modifiers { control: true, .. },
                    ..
                },
            ) => {
                // On mac, a ctrl-left click should be handled as a right click.
                *event = MouseDownEvent {
                    button: MouseButton::Right,
                    modifiers: Modifiers {
                        control: false,
                        ..event.modifiers
                    },
                    click_count: 1,
                    ..*event
                };
            }

            // Handles focusing click.
            PlatformInput::MouseDown(
                event @ MouseDownEvent {
                    button: MouseButton::Left,
                    ..
                },
            ) if (lock.first_mouse) => {
                *event = MouseDownEvent {
                    first_mouse: true,
                    ..*event
                };
                lock.first_mouse = false;
            }

            // Because we map a ctrl-left_down to a right_down -> right_up let's ignore
            // the ctrl-left_up to avoid having a mismatch in button down/up events if the
            // user is still holding ctrl when releasing the left mouse button
            PlatformInput::MouseUp(
                event @ MouseUpEvent {
                    button: MouseButton::Left,
                    modifiers: Modifiers { control: true, .. },
                    ..
                },
            ) => {
                *event = MouseUpEvent {
                    button: MouseButton::Right,
                    modifiers: Modifiers {
                        control: false,
                        ..event.modifiers
                    },
                    click_count: 1,
                    ..*event
                };
            }

            _ => {}
        };

        match &event {
            PlatformInput::MouseDown(_) => {
                drop(lock);
                unsafe {
                    let input_context: *mut AnyObject = msg_send![this, inputContext];
                    if !input_context.is_null() {
                        let _: Bool = msg_send![input_context, handleEvent: native_event];
                    }
                }
                lock = window_state.as_ref().lock();
            }
            PlatformInput::MouseMove(
                event @ MouseMoveEvent {
                    pressed_button: Some(_),
                    ..
                },
            ) => {
                // Synthetic drag is used for selecting long buffer contents while buffer is being scrolled.
                // External file drag and drop is able to emit its own synthetic mouse events which will conflict
                // with these ones.
                if !lock.external_files_dragged {
                    lock.synthetic_drag_counter += 1;
                    let executor = lock.foreground_executor.clone();
                    executor
                        .spawn(synthetic_drag(
                            weak_window_state,
                            lock.synthetic_drag_counter,
                            event.clone(),
                            lock.background_executor.clone(),
                        ))
                        .detach();
                }
            }

            PlatformInput::MouseUp(MouseUpEvent { .. }) => {
                lock.synthetic_drag_counter += 1;
            }

            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers,
                capslock,
            }) => {
                // Only raise modifiers changed event when they have actually changed
                if let Some(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                    modifiers: prev_modifiers,
                    capslock: prev_capslock,
                })) = &lock.previous_modifiers_changed_event
                    && prev_modifiers == modifiers
                    && prev_capslock == capslock
                {
                    return;
                }

                lock.previous_modifiers_changed_event = Some(event.clone());
            }

            _ => {}
        }

        gesture_present::dispatch_event(&window_state, lock, native_event, event, gesture_phase);
    }
}

impl MacWindowState {
    fn frame_source_attached(&self) -> bool {
        match &self.frame_source {
            FrameSource::Metal(frames) => frames.is_attached(),
            FrameSource::DisplayLink(source) => {
                source.as_ref().is_some_and(WindowFrameSource::is_attached)
            }
        }
    }

    fn frame_source_running(&self) -> bool {
        match &self.frame_source {
            FrameSource::Metal(frames) => frames.is_attached(),
            FrameSource::DisplayLink(source) => {
                source.as_ref().is_some_and(WindowFrameSource::is_running)
            }
        }
    }
}

fn visibility(state: &MacWindowState) -> WindowVisibility {
    if state.is_occlusion_visible() {
        WindowVisibility::Visible
    } else {
        WindowVisibility::Hidden
    }
}

fn report_visibility(window_state: &Rc<Mutex<MacWindowState>>) {
    let state = window_state.lock();
    if state.last_visibility.is_none() {
        return;
    }
    let executor = state.foreground_executor.clone();
    drop(state);

    // AppKit can notify while GPUI is updating a window. Deliver observers
    // after that update completes, as activation notifications do. The state
    // is read at delivery rather than captured here so a burst of
    // notifications collapses to the final value.
    executor
        .spawn({
            let window_state = window_state.clone();
            async move {
                layout_writes::after_callbacks().await;
                let mut state = window_state.lock();
                let visibility = visibility(&state);
                if state.last_visibility == Some(visibility) {
                    return;
                }
                state.last_visibility = Some(visibility);
                if let Some(mut callback) = state.visibility_callback.take() {
                    drop(state);
                    callback(visibility);
                    window_state.lock().visibility_callback = Some(callback);
                }
            }
        })
        .detach();
}

fn traffic_light_request_without_frame<P: deferred_presents::Pending>(
    requests: &traffic_lights::TrafficLightRequests,
    presents: &deferred_presents::DeferredPresents<P, native_views::Layout>,
) -> Option<traffic_lights::TrafficLightRequest> {
    let request = requests.pending()?;
    let frame_owned = presents.holds_layout(|layout| layout.traffic_light == Some(request));
    (!frame_owned).then_some(request)
}

fn place_traffic_lights(window_state: &Rc<Mutex<MacWindowState>>) {
    if layout_writes::in_layout_or_display_callback() {
        schedule_traffic_light_layout(window_state);
    } else {
        window_state.lock().move_traffic_light();
    }
}

fn put_back_traffic_lights(window_state: &Weak<Mutex<MacWindowState>>) {
    let Some(window_state) = window_state.upgrade() else {
        return;
    };
    let Some(mut lock) = window_state.try_lock() else {
        return;
    };
    if lock.closed.load(Ordering::Acquire)
        || lock.traffic_light_position.is_none()
        || lock.traffic_light_frames.is_none()
        || lock.uses_fullscreen_backdrop()
    {
        return;
    }
    if layout_writes::in_layout_or_display_callback() {
        drop(lock);
        schedule_traffic_light_layout(&window_state);
        return;
    }
    lock.move_traffic_light();
}

fn schedule_traffic_light_layout(window_state: &Rc<Mutex<MacWindowState>>) {
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) || lock.pending_traffic_light_layout {
        return;
    }
    lock.pending_traffic_light_layout = true;
    drop(lock);
    after_window_callbacks(window_state, |state| {
        let mut lock = state.lock();
        lock.pending_traffic_light_layout = false;
        match traffic_light_request_without_frame(
            &lock.traffic_light_requests,
            &lock.deferred_presents,
        ) {
            Some(request) => lock.apply_traffic_light_request(request),
            None => lock.move_traffic_light(),
        }
    });
}

extern "C" fn window_did_change_occlusion_state(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.lock();
    if lock.is_occlusion_visible() {
        lock.last_frame_at = std::time::Instant::now();
        let was_occlusion_parked = lock.drawable_parking.is_occlusion_parked();
        let unparked = lock.unpark_drawables() && was_occlusion_parked;
        drop(lock);
        schedule_traffic_light_layout(&window_state);
        if unparked {
            request_unparked_frame(&window_state);
        }
        window_state.lock().start_display_link(&window_state);
        fetch_landing::shown_without_link(&window_state);
    } else {
        lock.exit_gesture_mode();
        lock.stop_display_link();
        lock.park_drawables();
        drop(lock);
    }
    report_visibility(&window_state);
}

fn request_unparked_frame(window_state: &Rc<Mutex<MacWindowState>>) {
    let scheduled = {
        let mut lock = window_state.lock();
        !lock.closed.load(Ordering::Acquire) && lock.commit_request.request()
    };
    if scheduled {
        schedule_commit_display(window_state);
    }
}

const SHEET_DIMMING_VIEW_CLASS: &CStr = c"NSSheetEffectDimmingView";
const SHEET_END_POLL: Duration = Duration::from_millis(50);

thread_local! {
    static HOST_RESTORES: RefCell<Vec<(usize, u64, TrafficLightFrames)>> = const { RefCell::new(Vec::new()) };
    static NEXT_HOST_RESTORE: Cell<u64> = const { Cell::new(0) };
}

fn hold_host_restore(host: usize, frames: TrafficLightFrames) -> u64 {
    let token = NEXT_HOST_RESTORE.with(|next| {
        next.set(next.get() + 1);
        next.get()
    });
    HOST_RESTORES.with_borrow_mut(|restores| {
        restores.retain(|(held, _, _)| *held != host);
        restores.push((host, token, frames));
    });
    token
}

fn holds_host_restore(host: usize, token: u64) -> bool {
    HOST_RESTORES.with_borrow(|restores| {
        restores
            .iter()
            .any(|(held, held_token, _)| *held == host && *held_token == token)
    })
}

fn take_host_restore(host: usize, token: Option<u64>) -> Option<TrafficLightFrames> {
    HOST_RESTORES.with_borrow_mut(|restores| {
        let index = restores.iter().position(|(held, held_token, _)| {
            *held == host && token.is_none_or(|token| token == *held_token)
        })?;
        Some(restores.remove(index).2)
    })
}

fn sheet_holds_theme_widgets(window: &NSWindow) -> bool {
    let sheet: *mut AnyObject = unsafe { msg_send![window, attachedSheet] };
    if !sheet.is_null() {
        return true;
    }
    let Some(theme_frame) = window
        .contentView()
        .and_then(|content_view| unsafe { content_view.superview() })
    else {
        return false;
    };
    theme_frame.subviews().iter().any(|view| {
        let object: &AnyObject = view.as_ref();
        object.class().name() == SHEET_DIMMING_VIEW_CLASS
    })
}

extern "C" fn window_did_end_sheet(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let Some(window_state) = (unsafe { window_state_if_set(this) }) else {
        return;
    };
    schedule_traffic_light_layout(&window_state);
}

extern "C" fn window_did_resize(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let layout_guard = layout_writes::enter_layout_callback();
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.lock();
    lock.invalidate_geometry_cache();
    layout_guard.record(Writer::Callback, lock.native_window());
    if layout_guard.is_nested() {
        drop(lock);
        schedule_traffic_light_layout(&window_state);
    } else {
        lock.move_traffic_light();
        if lock.pending_drawable_size.is_some()
            && !lock.pending_resize
            && lock.resize_callback.is_some()
        {
            drop(layout_guard);
            gesture_present::present_resize(&window_state, lock);
        }
    }
}

extern "C" fn window_will_enter_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.fullscreen_restore_bounds = lock.bounds();
    lock.is_entering_fullscreen = true;
    lock.is_exiting_fullscreen = false;
    lock.pre_fullscreen_traffic_light_frames = lock.traffic_light_frames;
    if !layout_writes::in_layout_or_display_callback() {
        lock.restore_traffic_light();
    } else {
        lock.schedule_host_button_restore();
    }
    lock.apply_fullscreen_titlebar_opacity();
    drop(lock);
    sync_fullscreen_backdrop(&window_state);
}

extern "C" fn window_did_enter_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.lock();
    lock.is_entering_fullscreen = false;
    lock.invalidate_geometry_cache();
    drop(lock);
    sync_fullscreen_backdrop(&window_state);
}

extern "C" fn window_did_fail_to_enter_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.is_entering_fullscreen = false;
    lock.restore_windowed_titlebar_transparency();
    lock.traffic_light_frames = lock.pre_fullscreen_traffic_light_frames.take();
    drop(lock);
    place_traffic_lights(&window_state);
    sync_fullscreen_backdrop(&window_state);
}

extern "C" fn window_will_exit_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.is_exiting_fullscreen = true;
    lock.restore_windowed_titlebar_transparency();
    drop(lock);
    place_traffic_lights(&window_state);
    sync_fullscreen_backdrop(&window_state);
}

extern "C" fn window_did_fail_to_exit_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.is_exiting_fullscreen = false;
    if lock.is_fullscreen() {
        lock.apply_fullscreen_titlebar_opacity();
    }
    if !layout_writes::in_layout_or_display_callback() {
        lock.restore_traffic_light();
    } else {
        lock.schedule_host_button_restore();
    }
    drop(lock);
    sync_fullscreen_backdrop(&window_state);
}

extern "C" fn window_did_exit_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.is_entering_fullscreen = false;
    lock.is_exiting_fullscreen = false;
    lock.traffic_light_frames = lock.pre_fullscreen_traffic_light_frames.take();
    lock.invalidate_geometry_cache();
    drop(lock);
    place_traffic_lights(&window_state);
    sync_fullscreen_backdrop(&window_state);
}

pub(crate) fn is_macos_version_at_least(version: NSOperatingSystemVersion) -> bool {
    static OS_VERSION: OnceLock<NSOperatingSystemVersion> = OnceLock::new();
    let current = *OS_VERSION.get_or_init(|| NSProcessInfo::processInfo().operatingSystemVersion());
    (
        current.majorVersion,
        current.minorVersion,
        current.patchVersion,
    ) >= (
        version.majorVersion,
        version.minorVersion,
        version.patchVersion,
    )
}

fn ns_error_description(error: *mut AnyObject) -> String {
    if error.is_null() {
        return "unknown error".to_owned();
    }
    unsafe {
        let description: *mut AnyObject = msg_send![error, localizedDescription];
        description.to_str().to_owned()
    }
}

extern "C" fn window_did_move(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.lock();
    lock.cached_view_frame.set(None);
    lock.cached_bounds.set(None);
    lock.cached_display_id.set(None);
    if lock.pending_move || lock.moved_callback.is_none() {
        return;
    }
    if layout_writes::in_layout_or_display_callback() {
        lock.pending_move = true;
        drop(lock);
        after_window_callbacks(&window_state, deliver_move);
    } else {
        drop(lock);
        deliver_move(&window_state);
    }
}

fn deliver_move(window_state: &Rc<Mutex<MacWindowState>>) {
    let mut lock = window_state.lock();
    lock.pending_move = false;
    if let Some(mut callback) = lock.moved_callback.take() {
        drop(lock);
        callback();
        window_state.lock().moved_callback = Some(callback);
    }
}

fn notify_resize(window_state: &Rc<Mutex<MacWindowState>>, nested: bool) {
    let mut lock = window_state.lock();
    if lock.pending_resize || lock.resize_callback.is_none() {
        return;
    }
    if nested {
        lock.pending_resize = true;
        drop(lock);
        after_window_callbacks(window_state, |state| {
            state.lock().pending_resize = false;
            notify_resize(state, false);
        });
    } else if let Some(mut callback) = lock.resize_callback.take() {
        let content_size = lock.content_size();
        let scale_factor = lock.scale_factor();
        drop(lock);
        callback(content_size, scale_factor);
        window_state.lock().resize_callback = Some(callback);
    }
}

fn update_window_scale_factor(window_state: &Rc<Mutex<MacWindowState>>, nested: bool) {
    let mut lock = window_state.as_ref().lock();
    lock.cached_scale_factor.set(None);
    lock.cached_view_frame.set(None);
    let scale_factor = lock.scale_factor();
    let size = lock.content_size();
    let drawable_size = size.to_device_pixels(scale_factor);
    let layer = lock.renderer.layer_ptr().cast::<AnyObject>();
    if !layer.is_null() {
        unsafe {
            let _: () = msg_send![
                layer,
                setContentsScale: scale_factor as f64
            ];
        }
    }

    lock.set_drawable_size(drawable_size);
    crate::fast::composition::scale_factor_changed(&mut lock, scale_factor, drawable_size);

    drop(lock);
    notify_resize(window_state, nested);
}

extern "C" fn window_did_change_screen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.invalidate_screen_cache();
    if let FrameSource::Metal(metal_frames) = &lock.frame_source
        && (metal_frames.is_attached() || metal_frames.is_in_gesture_mode())
    {
        metal_frames.set_refresh_interval(gesture_present::refresh_interval(&lock));
    } else {
        lock.start_display_link(&window_state);
    }
    drop(lock);
    fetch_landing::shown_without_link(&window_state);
    update_window_scale_factor(
        &window_state,
        layout_writes::in_layout_or_display_callback(),
    );
    report_display_change(&window_state);
}

fn report_display_change(window_state: &Rc<Mutex<MacWindowState>>) {
    let executor = window_state.lock().foreground_executor.clone();
    // AppKit can post screen changes while GPUI is updating a window, e.g.
    // from `setFrame:`, so deliver after that update completes.
    executor
        .spawn({
            let window_state = window_state.clone();
            async move {
                layout_writes::after_callbacks().await;
                let callback = window_state.lock().display_changed_callback.take();
                if let Some(mut callback) = callback {
                    callback();
                    window_state.lock().display_changed_callback = Some(callback);
                }
            }
        })
        .detach();
}

extern "C" fn window_did_change_key_status(this: &AnyObject, selector: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.lock();
    let is_active = lock.native_window().isKeyWindow();
    lock.cached_is_active.set(Some(is_active));

    // AppKit also unhides the cursor on activation changes, so mirror that here.
    lock.cursor_visible.store(true, Ordering::Relaxed);

    // When opening a pop-up while the application isn't active, Cocoa sends a spurious
    // `windowDidBecomeKey` message to the previous key window even though that window
    // isn't actually key. This causes a bug if the application is later activated while
    // the pop-up is still open, making it impossible to activate the previous key window
    // even if the pop-up gets closed. The only way to activate it again is to de-activate
    // the app and re-activate it, which is a pretty bad UX.
    // The following code detects the spurious event and invokes `resignKeyWindow`:
    // in theory, we're not supposed to invoke this method manually but it balances out
    // the spurious `becomeKeyWindow` event and helps us work around that bug.
    if selector == sel!(windowDidBecomeKey:) && !is_active {
        let native_window = lock.native_window;
        drop(lock);
        unsafe {
            let _: () = msg_send![native_window, resignKeyWindow];
        }
        return;
    }

    let executor = lock.foreground_executor.clone();
    let looks_key = backdrop_looks_key_window(lock.native_window());
    if let Some(backdrop) = &lock.backdrop {
        backdrop.set_key(looks_key);
    }
    sync_effect_backings(&mut lock, looks_key);
    drop(lock);
    crate::fast::composition::window_activation_changed(&window_state, is_active);

    let is_focused = {
        let lock = window_state.lock();
        is_active && native_views::gpui_view_is_focused(&lock)
    };
    queue_a11y_focus_update(&window_state, is_focused);

    if selector == sel!(windowDidBecomeKey:) && is_active {
        native_views::report_held_modifiers_later(window_state.clone());
        native_views::reconcile_first_responder(&window_state);
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) {
            return;
        }

        if lock.activated_least_once {
            queue_display_frame(&window_state, lock);
        } else {
            lock.activated_least_once = true;
        }
    }

    executor
        .spawn(async move {
            layout_writes::after_callbacks().await;
            let mut lock = window_state.as_ref().lock();
            if lock.closed.load(Ordering::Acquire) {
                return;
            }
            if is_active {
                lock.move_traffic_light();
            }

            if let Some(mut callback) = lock.activate_callback.take() {
                drop(lock);
                callback(is_active);
                window_state.lock().activate_callback = Some(callback);
            };
        })
        .detach();
}

extern "C" fn window_should_close(this: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    if let Some(mut callback) = lock.should_close_callback.take() {
        drop(lock);
        let should_close = callback();
        window_state.lock().should_close_callback = Some(callback);
        should_close.to_objc()
    } else {
        Bool::YES
    }
}

extern "C" fn close_window(this: &AnyObject, _: Sel) {
    unsafe {
        let window_state = get_window_state(this);
        let (close_callback, simple_fullscreen_state) = {
            let mut lock = window_state.as_ref().lock();
            lock.closed.store(true, Ordering::Release);
            lock.exit_gesture_mode();
            lock.stop_display_link();
            lock.stop_deferred_presents();
            (
                lock.close_callback.take(),
                lock.simple_fullscreen_state.take(),
            )
        };

        native_views::cancel_pending(&window_state);
        if simple_fullscreen_state.is_some() {
            pop_simple_fullscreen_presentation_options();
        }

        if let Some(callback) = close_callback {
            callback();
        }

        let _: () = msg_send![super(this, class!(NSWindow)), close];
    }
}

extern "C" fn make_backing_layer(this: &AnyObject, _: Sel) -> *mut AnyObject {
    let window_state = unsafe { get_window_state(this) };
    let window_state = window_state.as_ref().lock();
    window_state.renderer.layer_ptr() as *mut AnyObject
}

extern "C" fn view_did_change_backing_properties(this: &AnyObject, _: Sel) {
    let layout_guard = layout_writes::enter_layout_callback();
    let window_state = unsafe { get_window_state(this) };
    layout_guard.record(Writer::Callback, window_state.lock().native_window());
    update_window_scale_factor(&window_state, layout_guard.is_nested());
}

extern "C" fn set_frame_size(this: &AnyObject, _: Sel, size: NSSize) {
    fn convert(value: NSSize) -> Size<Pixels> {
        Size {
            width: px(value.width as f32),
            height: px(value.height as f32),
        }
    }

    let layout_guard = layout_writes::enter_layout_callback();
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();

    let new_size = convert(size);
    let old_size = unsafe {
        let old_frame: NSRect = msg_send![this, frame];
        convert(old_frame.size)
    };

    if old_size == new_size {
        return;
    }

    layout_guard.record(Writer::Callback, lock.native_window());

    unsafe {
        let _: () = msg_send![super(this, class!(NSView)), setFrameSize: size];
    }

    lock.invalidate_geometry_cache();
    if lock.host.is_none() {
        lock.cached_content_size.set(Some(new_size));
    }

    let scale_factor = lock.scale_factor();
    let drawable_size = new_size.to_device_pixels(scale_factor);
    lock.set_drawable_size(drawable_size);
    crate::fast::composition::drawable_size_changed(&mut lock, drawable_size);

    drop(lock);
    native_views::with_backdrop(&window_state, |backdrop, host, _| {
        backdrop.resize_blurs(host.bounds().size);
    });
    notify_resize(&window_state, layout_guard.is_nested());
}

extern "C" fn display_layer(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let display_guard = layout_writes::enter_display_callback();
    let window_state = unsafe { get_window_state(this) };
    let lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) {
        return;
    }
    display_guard.record(Writer::Callback, lock.native_window());
    queue_display_frame(&window_state, lock);
}

fn queue_display_frame(
    window_state: &Rc<Mutex<MacWindowState>>,
    mut lock: parking_lot::MutexGuard<'_, MacWindowState>,
) {
    if lock.request_frame_callback.is_some() && lock.commit_request.display() {
        drop(lock);
        schedule_commit_display(window_state);
    }
}

fn present_commit_frame(window_state: &Rc<Mutex<MacWindowState>>) {
    let signal_at = PlatformFrameSignal::capture(scheduler::Instant::now);
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) {
        return;
    }
    if layout_writes::in_layout_or_display_callback() {
        queue_display_frame(window_state, lock);
        return;
    }
    if lock.in_frame_callback || lock.in_commit_frame {
        return;
    }
    if std::mem::take(&mut lock.pending_material_motion)
        && !lock.keeps_drawables_parked()
        && let FrameSource::Metal(frames) = &lock.frame_source
    {
        let frames = frames.clone();
        let interval = gesture_present::refresh_interval(&lock);
        if frames.enter_material_motion_mode(&mut lock.renderer, interval) {
            let requested = lock.commit_request.hand_off_to_next_frame();
            frames.mark_gesture_wanted();
            let retry = requested || lock.unpresented_frames > 0;
            drop(lock);
            if retry {
                gesture_present::schedule_immediate(window_state, &frames);
            } else {
                gesture_present::schedule_tick(window_state, &frames);
            }
            return;
        }
    }
    if let FrameSource::Metal(frames) = &lock.frame_source
        && frames.is_in_gesture_mode()
    {
        let frames = frames.clone();
        drop(lock);
        frames.mark_gesture_wanted();
        gesture_present::present_if_due(window_state, &frames);
        return;
    }
    if let Some(mut callback) = lock.request_frame_callback.take() {
        let pending = lock.drawable_acquisition.is_pending();
        let requested = lock.commit_request.take_for_layer(pending);
        crate::fast::composition::set_presents_with_transaction(&mut lock, true);
        lock.in_commit_frame = true;
        lock.commit_frame_drew = false;
        if let FrameSource::Metal(frames) = &lock.frame_source {
            frames.begin_commit_frame();
        }
        lock.frame_demand.take();
        if pending {
            lock.frame_demand.request();
        }
        lock.stop_display_link();
        drop(lock);
        callback(RequestFrameOptions {
            signal_at,
            signal_source: FrameRequestSource::NativeCallback,
            require_presentation: requested,
            ..Default::default()
        });

        let mut lock = window_state.lock();
        lock.in_commit_frame = false;
        lock.flush_traffic_light_no_frame_carried();
        if let FrameSource::Metal(frames) = &lock.frame_source {
            let idle = !lock.frame_demand.pending()
                && lock.unpresented_frames == 0
                && !lock.commit_request.is_pending();
            frames.end_commit_frame(lock.commit_frame_drew, idle);
        }
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        lock.request_frame_callback = Some(callback);
        crate::fast::composition::set_presents_with_transaction(&mut lock, false);
        let wants_more = lock.frame_demand.pending() || lock.unpresented_frames > 0;
        if lock.pending_material_motion && wants_more {
            lock.request_direct_frame(window_state);
            return;
        }
        let route = lock
            .present_mode
            .after_discrete_frame(wants_more, std::time::Instant::now());
        if route == present_mode::FrameRoute::DisplayLink {
            lock.start_display_link(window_state);
        }
        if wants_more {
            fetch_landing::arm_without_link(&mut lock);
        }
        drop(lock);
        native_views::check_pointer_after_frame(window_state);
    }
}

/// Brings presentations of inputs from the presented handlers' system thread
/// to the main thread, where the window's latency callback receives them.
struct InputLatencyDelivery {
    source: DispatchRetained<DispatchSource>,
    sink: Arc<LatencySink>,
    window_state: *const Mutex<MacWindowState>,
}

impl InputLatencyDelivery {
    fn new(window_state: Weak<Mutex<MacWindowState>>) -> Self {
        let window_state = Weak::into_raw(window_state);
        let source = unsafe {
            let source = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(DispatchQueue::main()),
            );
            source.set_context(window_state as *mut c_void);
            source.set_event_handler_f(deliver_input_latency);
            // Resume before this source can ever be dropped: destroying a
            // suspended dispatch source is undefined behavior (#50875).
            source.resume();
            source
        };
        let sink = Arc::new(LatencySink::new({
            let source = source.clone();
            move || source.merge_data(1)
        }));
        Self {
            source,
            sink,
            window_state,
        }
    }
}

impl Drop for InputLatencyDelivery {
    fn drop(&mut self) {
        // The event handler only runs on the main queue, and cancelling here,
        // also on the main thread, guarantees it never runs again, so its
        // context can be released. Handlers still holding the sink merge into
        // the cancelled source harmlessly.
        self.source.cancel();
        drop(unsafe { Weak::from_raw(self.window_state) });
    }
}

extern "C" fn deliver_input_latency(context: *mut c_void) {
    let window_state =
        mem::ManuallyDrop::new(unsafe { Weak::from_raw(context as *const Mutex<MacWindowState>) });
    let Some(window_state) = window_state.upgrade() else {
        return;
    };
    let mut lock = window_state.lock();
    let Some(sink) = lock
        .input_latency_delivery
        .as_ref()
        .map(|delivery| delivery.sink.clone())
    else {
        return;
    };
    let presented = sink.take();
    let Some(mut callback) = lock.input_latency_callback.take() else {
        return;
    };
    drop(lock);
    let (now_seconds, now) = crate::display_link::host_time_now();
    for presented in presented {
        if let Some(sample) = presented.sample(now_seconds, now) {
            callback(sample);
        }
    }
    let mut lock = window_state.lock();
    if lock.input_latency_callback.is_none() && lock.input_latency_delivery.is_some() {
        lock.input_latency_callback = Some(callback);
    }
}

const BEFORE_CA_COMMIT_ORDER: CFIndex = 1_000_000;
const WAKE_COMMIT_YIELD: std::time::Duration = std::time::Duration::from_millis(7);

extern "C" fn release_weak_window_state(info: *const c_void) {
    if !info.is_null() {
        unsafe {
            let _ = Weak::from_raw(info.cast::<Mutex<MacWindowState>>());
        }
    }
}

fn observed_window(info: *mut c_void) -> Option<Rc<Mutex<MacWindowState>>> {
    if info.is_null() {
        return None;
    }
    let weak =
        mem::ManuallyDrop::new(unsafe { Weak::from_raw(info.cast::<Mutex<MacWindowState>>()) });
    weak.upgrade()
}

extern "C" fn commit_display_before_waiting(
    _observer: CFRunLoopObserverRef,
    _activity: CFRunLoopActivity,
    info: *mut c_void,
) {
    let Some(state) = observed_window(info) else {
        return;
    };
    let action = {
        let mut lock = state.lock();
        let closed = lock.closed.load(Ordering::Acquire);
        let now = std::time::Instant::now();
        if !closed
            && !lock.pending_material_motion
            && let FrameSource::Metal(frames) = &lock.frame_source
            && frames.is_attached()
            && frames.has_follow_up()
            && !lock.native_window().inLiveResize()
        {
            let interval = lock.cached_refresh_interval();
            lock.commit_request.yield_to_link(now, interval);
        }
        lock.commit_request.before_waiting(closed, now)
    };
    use commit_request::BeforeWaiting;
    match action {
        BeforeWaiting::Idle => {}
        BeforeWaiting::Commit => present_commit_frame(&state),
        BeforeWaiting::AfterCallback | BeforeWaiting::YieldFor(_) => {
            let lock = state.lock();
            let deadline = lock.commit_request.link_deadline();
            let background = lock.background_executor.clone();
            let weak = Rc::downgrade(&state);
            lock.foreground_executor
                .spawn(async move {
                    if let BeforeWaiting::YieldFor(remaining) = action {
                        background.timer(remaining).await;
                    }
                    layout_writes::after_callbacks().await;
                    if let Some(state) = weak.upgrade()
                        && state.lock().commit_request.link_deadline() == deadline
                    {
                        schedule_commit_display(&state);
                    }
                })
                .detach();
        }
    }
}

fn schedule_before_ca_commit(
    window_state: &Rc<Mutex<MacWindowState>>,
    callback: CFRunLoopObserverCallBack,
) -> bool {
    let info = Weak::into_raw(Rc::downgrade(window_state))
        .cast::<c_void>()
        .cast_mut();
    let mut context = CFRunLoopObserverContext {
        version: 0,
        info,
        retain: None,
        release: Some(release_weak_window_state),
        copyDescription: None,
    };
    unsafe {
        let observer = CFRunLoopObserverCreate(
            kCFAllocatorDefault,
            kCFRunLoopBeforeWaiting,
            0,
            BEFORE_CA_COMMIT_ORDER,
            callback,
            &mut context,
        );
        if observer.is_null() {
            release_weak_window_state(info);
            false
        } else {
            let run_loop = CFRunLoopGetMain();
            CFRunLoopAddObserver(run_loop, observer, kCFRunLoopCommonModes);
            CFRelease(observer.cast());
            CFRunLoopWakeUp(run_loop);
            true
        }
    }
}

fn schedule_commit_display(window_state: &Rc<Mutex<MacWindowState>>) {
    if !schedule_before_ca_commit(window_state, commit_display_before_waiting) {
        after_window_callbacks(window_state, |state| {
            let mut lock = state.lock();
            if lock.commit_request.observer_failed() {
                drop(lock);
                present_commit_frame(state);
            }
        });
    }
}

extern "C" fn step(view: *mut c_void) {
    let view = view as *mut AnyObject;
    let window_state = unsafe { get_window_state(&*view) };
    if layout_writes::in_layout_or_display_callback() {
        return;
    }
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) {
        return;
    }

    let state = &mut *lock;
    let FrameSource::DisplayLink(Some(source)) = &mut state.frame_source else {
        return;
    };
    if !source.is_running() {
        return;
    }
    if !state.frame_demand.take() {
        source.pause();
        return;
    }
    let Some(mut callback) = state.request_frame_callback.take() else {
        source.pause();
        return;
    };
    let signal = source.take_signal();
    let pending = lock.drawable_acquisition.is_pending();
    let requested = lock.commit_request.take_for_layer(pending);
    if pending {
        lock.frame_demand.request();
    }
    let (signal_at, signal_source) = signal.map_or(
        (None, FrameRequestSource::NativeCallback),
        |(at, source)| (Some(at), source),
    );
    crate::fast::composition::present_for_native_views(&mut lock);
    lock.in_link_step = true;
    drop(lock);
    callback(RequestFrameOptions {
        signal_at,
        signal_source,
        require_presentation: requested,
        ..Default::default()
    });
    let mut lock = window_state.lock();
    lock.in_link_step = false;
    lock.flush_traffic_light_no_frame_carried();
    lock.request_frame_callback = Some(callback);
    let idle = !lock.frame_demand.pending();
    if idle && let FrameSource::DisplayLink(Some(source)) = &mut lock.frame_source {
        source.pause();
    }
    let park = idle && lock.idle_park_task.is_none();
    drop(lock);
    if park {
        schedule_idle_park(&window_state);
    }
    native_views::check_pointer_after_frame(&window_state);
}

fn record_latency_input(
    metal_frames: &MetalFrames,
    native_event: *mut AnyObject,
    event: Option<&PlatformInput>,
) {
    let kind = match event {
        Some(PlatformInput::Scroll(scroll)) if scroll.momentum_phase != ScrollPhase::None => {
            InputKind::Momentum
        }
        Some(PlatformInput::Scroll(_)) => InputKind::Scroll,
        Some(PlatformInput::Pinch(_)) => InputKind::Magnify,
        _ => return,
    };
    let timestamp: f64 = unsafe { msg_send![native_event, timestamp] };
    metal_frames.record_input(kind, timestamp);
}

const IDLE_PARK_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

fn schedule_idle_park(window_state: &Rc<Mutex<MacWindowState>>) {
    let (foreground, background) = {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire)
            || lock.films_while_hidden
            || !lock.drawable_parking.can_park_idle()
        {
            return;
        }
        lock.last_frame_at = std::time::Instant::now();
        if lock.idle_park_task.is_some() {
            return;
        }
        (
            lock.foreground_executor.clone(),
            lock.background_executor.clone(),
        )
    };
    let weak = Rc::downgrade(window_state);
    let task = foreground.spawn(async move {
        let mut wait = IDLE_PARK_DELAY;
        loop {
            background.timer(wait).await;
            let Some(window_state) = weak.upgrade() else {
                return;
            };
            let mut lock = window_state.lock();
            if lock.closed.load(Ordering::Acquire)
                || lock.films_while_hidden
                || !lock.drawable_parking.can_park_idle()
            {
                lock.idle_park_task.take();
                return;
            }
            let elapsed = lock.last_frame_at.elapsed();
            if elapsed < IDLE_PARK_DELAY {
                wait = IDLE_PARK_DELAY - elapsed;
                continue;
            }
            lock.idle_park_task.take();
            if lock.deferred_presents.is_empty() && !lock.frame_demand.pending() {
                lock.park_idle_drawables();
                let callback = lock.idle_park_callback.take();
                drop(lock);
                if let Some(mut callback) = callback {
                    callback();
                    let mut lock = window_state.lock();
                    if lock.idle_park_callback.is_none() {
                        lock.idle_park_callback = Some(callback);
                    }
                }
            }
            return;
        }
    });
    window_state.lock().idle_park_task = Some(task);
}

fn watches_metal_link(mode: &present_mode::PresentMode, source: &FrameSource) -> bool {
    mode.is_direct()
        && mode.wants_link()
        && matches!(source, FrameSource::Metal(frames) if frames.is_attached())
}

fn schedule_link_detach(state: &mut MacWindowState, window_state: &Rc<Mutex<MacWindowState>>) {
    if state.link_detach_task.is_some()
        || state.closed.load(Ordering::Acquire)
        || !watches_metal_link(&state.present_mode, &state.frame_source)
    {
        return;
    }
    let background = state.background_executor.clone();
    let weak = Rc::downgrade(window_state);
    let task = state.foreground_executor.spawn(async move {
        let mut wait = present_mode::DETACH_AFTER;
        loop {
            background.timer(wait).await;
            layout_writes::after_callbacks().await;
            let Some(window_state) = weak.upgrade() else {
                return;
            };
            let mut lock = window_state.lock();
            let link_idle = !lock.frame_demand.pending()
                && !lock.in_frame_callback
                && !lock.in_commit_frame
                && !lock.pending_material_motion
                && !matches!(
                    &lock.frame_source,
                    FrameSource::Metal(frames) if frames.is_in_gesture_mode()
                );
            let due = if lock.closed.load(Ordering::Acquire)
                || !watches_metal_link(&lock.present_mode, &lock.frame_source)
            {
                present_mode::Detach::Never
            } else {
                lock.present_mode
                    .detach_due(link_idle, std::time::Instant::now())
            };
            match due {
                present_mode::Detach::After(remaining) => {
                    wait = remaining;
                }
                present_mode::Detach::Never => {
                    lock.link_detach_task.take();
                    return;
                }
                present_mode::Detach::Now => {
                    lock.link_detach_task.take();
                    lock.present_mode.detached();
                    lock.stop_display_link();
                    return;
                }
            }
        }
    });
    state.link_detach_task = Some(task);
}

fn metal_frame(
    window_state: &Rc<Mutex<MacWindowState>>,
    update: &objc2_quartz_core::CAMetalDisplayLinkUpdate,
) {
    let signal_at = PlatformFrameSignal::capture(scheduler::Instant::now);
    let mut lock = window_state.lock();
    if lock.closed.load(Ordering::Acquire) {
        return;
    }
    lock.last_frame_at = std::time::Instant::now();
    let FrameSource::Metal(metal_frames) = &lock.frame_source else {
        return;
    };
    let metal_frames = metal_frames.clone();
    if layout_writes::in_layout_or_display_callback() || !lock.update_can_draw(&update.drawable()) {
        drop(lock);
        metal_frames.retry_update();
        return;
    }
    let Some(mut callback) = lock.request_frame_callback.take() else {
        if !lock.in_frame_callback && !lock.in_commit_frame {
            metal_frames.begin_frame();
            metal_frames.end_frame(false);
        }
        return;
    };
    let requested = lock.commit_request.take();
    metal_frames.watch_presentation(update);
    lock.in_frame_callback = true;
    lock.frame_drawable_discarded = false;
    lock.renderer.set_frame_drawable(Some(update.drawable()));
    drop(lock);
    metal_frames.begin_frame();
    callback(RequestFrameOptions {
        signal_at,
        signal_source: FrameRequestSource::NativeCallback,
        require_presentation: requested,
        target_presented_at: crate::display_link::host_time_instant(
            update.targetPresentationTimestamp(),
        ),
        ..Default::default()
    });
    let mut lock = window_state.lock();
    lock.in_frame_callback = false;
    let discarded = std::mem::take(&mut lock.frame_drawable_discarded);
    if !discarded && lock.deferred_presents.is_empty() {
        lock.flush_pending_traffic_light();
    }
    lock.request_frame_callback = Some(callback);
    let used_drawable = !discarded && lock.renderer.set_frame_drawable(None).is_none();
    let paused = metal_frames.end_update(used_drawable, requested || discarded);
    lock.present_mode.note_link_frame(std::time::Instant::now());
    if paused {
        schedule_link_detach(&mut lock, window_state);
    }
    let recommit = if lock.closed.load(Ordering::Acquire) {
        false
    } else {
        let missed = (requested || discarded) && !used_drawable;
        let motion = lock.pending_material_motion;
        let idle = paused && !used_drawable && lock.unpresented_frames == 0;
        match lock.commit_request.after_link_frame(missed, motion, idle) {
            commit_request::LinkCommit::Schedule => true,
            commit_request::LinkCommit::CancelMotion => {
                lock.cancel_pending_material_motion();
                false
            }
            commit_request::LinkCommit::None => false,
        }
    };
    drop(lock);
    if recommit {
        schedule_commit_display(window_state);
    }
    if paused && !used_drawable {
        schedule_idle_park(window_state);
    }
    native_views::check_pointer_after_frame(window_state);
}

extern "C" fn valid_attributes_for_marked_text(_: &AnyObject, _: Sel) -> *mut AnyObject {
    unsafe { msg_send![class!(NSArray), array] }
}

extern "C" fn has_marked_text(this: &AnyObject, _: Sel) -> Bool {
    let has_marked_text_result =
        with_input_handler(this, |input_handler| input_handler.marked_text_range()).flatten();

    has_marked_text_result.is_some().to_objc()
}

extern "C" fn marked_range(this: &AnyObject, _: Sel) -> NSRange {
    let marked_range_result =
        with_input_handler(this, |input_handler| input_handler.marked_text_range()).flatten();

    marked_range_result.map_or(NSRange::invalid(), |range| range.into())
}

extern "C" fn selected_range(this: &AnyObject, _: Sel) -> NSRange {
    let selected_range_result = with_input_handler(this, |input_handler| {
        input_handler.selected_text_range(false)
    })
    .flatten();

    selected_range_result.map_or(NSRange::invalid(), |selection| selection.range.into())
}

extern "C" fn first_rect_for_character_range(
    this: &AnyObject,
    _: Sel,
    range: NSRange,
    _: *mut NSRange,
) -> NSRect {
    let frame = get_frame(this);
    with_input_handler(this, |input_handler| {
        input_handler.bounds_for_range(range.to_range()?)
    })
    .flatten()
    .map_or(
        NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.)),
        |bounds| {
            NSRect::new(
                NSPoint::new(
                    frame.origin.x + bounds.origin.x.as_f32() as f64,
                    frame.origin.y + frame.size.height
                        - bounds.origin.y.as_f32() as f64
                        - bounds.size.height.as_f32() as f64,
                ),
                NSSize::new(
                    bounds.size.width.as_f32() as f64,
                    bounds.size.height.as_f32() as f64,
                ),
            )
        },
    )
}

fn get_frame(this: &AnyObject) -> NSRect {
    unsafe {
        let state = get_window_state(this);
        let lock = state.lock();
        let mut frame = lock.native_window().frame();
        let content_layout_rect: NSRect = msg_send![lock.native_window, contentLayoutRect];
        let style_mask: NSWindowStyleMask = msg_send![lock.native_window, styleMask];
        if !style_mask.contains(NSWindowStyleMask::FullSizeContentView) {
            frame.origin.y -= frame.size.height - content_layout_rect.size.height;
        }
        frame
    }
}

extern "C" fn insert_text(
    this: &AnyObject,
    _: Sel,
    text: *mut AnyObject,
    replacement_range: NSRange,
) {
    unsafe {
        let is_attributed_string: Bool = msg_send![text, isKindOfClass: class!(NSAttributedString)];
        let text: *mut AnyObject = if is_attributed_string == Bool::YES {
            msg_send![text, string]
        } else {
            text
        };

        let text = text.to_str();
        let replacement_range = replacement_range.to_range();
        with_input_handler(this, |input_handler| {
            input_handler.replace_text_in_range(replacement_range, text)
        });
    }
}

extern "C" fn set_marked_text(
    this: &AnyObject,
    _: Sel,
    text: *mut AnyObject,
    selected_range: NSRange,
    replacement_range: NSRange,
) {
    unsafe {
        let is_attributed_string: Bool = msg_send![text, isKindOfClass: class!(NSAttributedString)];
        let text: *mut AnyObject = if is_attributed_string == Bool::YES {
            msg_send![text, string]
        } else {
            text
        };
        let selected_range = selected_range.to_range();
        let replacement_range = replacement_range.to_range();
        let text = text.to_str();
        with_input_handler(this, |input_handler| {
            input_handler.replace_and_mark_text_in_range(replacement_range, text, selected_range)
        });
    }
}
extern "C" fn unmark_text(this: &AnyObject, _: Sel) {
    with_input_handler(this, |input_handler| input_handler.unmark_text());
}

extern "C" fn attributed_substring_for_proposed_range(
    this: &AnyObject,
    _: Sel,
    range: NSRange,
    actual_range: *mut NSRange,
) -> *mut AnyObject {
    with_input_handler(this, |input_handler| {
        let range = range.to_range()?;
        if range.is_empty() {
            return None;
        }
        let mut adjusted: Option<Range<usize>> = None;

        let selected_text = input_handler.text_for_range(range.clone(), &mut adjusted)?;
        if let Some(adjusted) = adjusted
            && adjusted != range
        {
            unsafe { actual_range.write(NSRange::from(adjusted)) };
        }
        unsafe {
            let string: *mut AnyObject = msg_send![class!(NSAttributedString), alloc];
            let string: *mut AnyObject =
                msg_send![string, initWithString: ns_string(&selected_text)];
            Some(string)
        }
    })
    .flatten()
    .unwrap_or(ptr::null_mut::<AnyObject>())
}

extern "C" fn do_command_by_selector(this: &AnyObject, _: Sel, selector: Sel) {
    let state = unsafe { get_window_state(this) };
    let keystroke = mem::replace(
        &mut state.as_ref().lock().keystroke_for_do_command,
        DoCommandKeystroke::Dispatched,
    );
    let mut composition_finished = None;
    let pending = match &keystroke {
        DoCommandKeystroke::Pending(key_down) => Some(&key_down.keystroke),
        _ => None,
    };
    let keystroke = if crate::fast::marked_text::finishes(pending, &mut composition_finished) {
        DoCommandKeystroke::Composing
    } else {
        keystroke
    };
    let selector = selector.name().to_string_lossy();

    let (keystroke, handled) = resolve_do_command(
        &selector,
        keystroke,
        |selector| {
            with_input_handler(this, |input_handler| {
                input_handler.do_command_by_selector(selector)
            })
            .unwrap_or(false)
        },
        |key_down| {
            let mut event_callback = state.as_ref().lock().event_callback.take()?;
            let result = event_callback(PlatformInput::KeyDown(key_down));
            state.as_ref().lock().event_callback = Some(event_callback);
            Some(!result.propagate)
        },
    );
    let mut lock = state.as_ref().lock();
    lock.keystroke_for_do_command = keystroke;
    if let Some(handled) = handled {
        lock.do_command_handled = Some(handled);
    }
}

#[derive(Debug)]
struct SeenKeyEquivalent {
    key_down: KeyDownEvent,
    event: usize,
    asked_input_method: bool,
}

#[derive(Debug, Default, PartialEq)]
enum DoCommandKeystroke {
    #[default]
    Idle,
    Pending(KeyDownEvent),
    Dispatched,
    LeftToCommands,
    Composing,
}

fn resolve_do_command(
    selector: &str,
    keystroke: DoCommandKeystroke,
    offer_to_input_handler: impl FnOnce(&str) -> bool,
    dispatch_keystroke: impl FnOnce(KeyDownEvent) -> Option<bool>,
) -> (DoCommandKeystroke, Option<bool>) {
    match keystroke {
        DoCommandKeystroke::Dispatched => (DoCommandKeystroke::Dispatched, None),
        DoCommandKeystroke::Idle => {
            offer_to_input_handler(selector);
            (DoCommandKeystroke::Idle, None)
        }
        DoCommandKeystroke::Composing => {
            offer_to_input_handler(selector);
            (DoCommandKeystroke::Composing, Some(true))
        }
        DoCommandKeystroke::LeftToCommands => (
            DoCommandKeystroke::LeftToCommands,
            offer_to_input_handler(selector).then_some(true),
        ),
        DoCommandKeystroke::Pending(key_down) => match dispatch_keystroke(key_down) {
            Some(true) => (DoCommandKeystroke::Dispatched, Some(true)),
            dispatched => (
                DoCommandKeystroke::LeftToCommands,
                if offer_to_input_handler(selector) {
                    Some(true)
                } else {
                    dispatched
                },
            ),
        },
    }
}

extern "C" fn view_did_change_effective_appearance(this: &AnyObject, _: Sel) {
    let layout_guard = layout_writes::enter_layout_callback();
    unsafe {
        let state = get_window_state(this);
        let (executor, closed) = {
            let mut lock = state.lock();
            lock.cached_appearance.set(None);
            layout_guard.record(Writer::AppearanceNotice, lock.native_window());
            if lock.closed.load(Ordering::Acquire) || lock.pending_appearance_change {
                return;
            }
            lock.pending_appearance_change = true;
            (lock.foreground_executor.clone(), lock.closed.clone())
        };
        let weak_state = Rc::downgrade(&state);
        executor
            .spawn(async move {
                layout_writes::after_callbacks().await;
                if_window_not_closed(closed, || {
                    let Some(state) = weak_state.upgrade() else {
                        return;
                    };
                    let appearance_changed_callback = {
                        let mut lock = state.lock();
                        lock.pending_appearance_change = false;
                        if lock.closed.load(Ordering::Acquire) {
                            return;
                        }
                        let effective: Option<Retained<NSAppearance>> =
                            msg_send![lock.native_window, effectiveAppearance];
                        let name = effective
                            .map(|appearance| appearance.name().to_string())
                            .unwrap_or_default();
                        if lock.delivered_appearance.as_deref() == Some(name.as_str()) {
                            None
                        } else {
                            lock.delivered_appearance = Some(name);
                            lock.appearance_changed_callback.take()
                        }
                    };

                    if let Some(mut callback) = appearance_changed_callback {
                        callback();
                        state.lock().appearance_changed_callback = Some(callback);
                    }

                    let mut lock = state.lock();
                    if lock.closed.load(Ordering::Acquire) {
                        return;
                    }
                    let looks_key = backdrop_looks_key_window(lock.native_window());
                    if let Some(backdrop) = &lock.backdrop {
                        backdrop.sync_backing(looks_key);
                    }
                    sync_effect_backings(&mut lock, looks_key);
                    lock.move_traffic_light();
                });
            })
            .detach();
    }
}

extern "C" fn accepts_first_mouse(this: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    lock.first_mouse = true;
    Bool::YES
}

// Reports which region of the view AppKit should treat as app-owned titlebar content
// (rather than a system-owned window-move region). When `app_owns_titlebar_drag` is
// true, we claim the entire view so AppKit neither drags the window from the titlebar
// nor waits to disambiguate double-clicks before delivering titlebar clicks (the macOS
// 27 delay); such windows implement dragging themselves via [`Window::start_window_move`].
// Otherwise we return an empty rect so AppKit's native titlebar dragging keeps working.
// This is independent of `NSWindow.isMovable`, so the Window-menu tiling items stay
// enabled regardless.
extern "C" fn opaque_rect_for_window_move_when_in_titlebar(this: &AnyObject, _: Sel) -> NSRect {
    let zero_rect = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
    let window_state = unsafe { get_window_state(this) };
    let app_owns_titlebar_drag = window_state.as_ref().lock().app_owns_titlebar_drag;
    if app_owns_titlebar_drag {
        unsafe { msg_send![this, bounds] }
    } else {
        zero_rect
    }
}

extern "C" fn character_index_for_point(this: &AnyObject, _: Sel, position: NSPoint) -> NSUInteger {
    let position = screen_point_to_gpui_point(this, position);
    with_input_handler(this, |input_handler| {
        input_handler.character_index_for_point(position)
    })
    .flatten()
    .unwrap_or(NSNotFound as NSUInteger)
}

fn screen_point_to_gpui_point(this: &AnyObject, position: NSPoint) -> Point<Pixels> {
    let frame = get_frame(this);
    let window_x = position.x - frame.origin.x;
    let window_y = frame.size.height - (position.y - frame.origin.y);

    point(px(window_x as f32), px(window_y as f32))
}

fn is_drag_from_this_window(this: &AnyObject, dragging_info: *mut AnyObject) -> bool {
    let source: *mut AnyObject = unsafe { msg_send![dragging_info, draggingSource] };
    let Some(window_state) = (unsafe { window_state_if_set(this) }) else {
        return std::ptr::eq(source as *const AnyObject, this as *const AnyObject);
    };
    let native_window = window_state.lock().native_window;
    std::ptr::eq(source as *const AnyObject, this as *const AnyObject)
        || std::ptr::eq(source, native_window)
        || ExternalDragSource::drags_from(source, &window_state)
}

extern "C" fn dragging_entered(
    this: &AnyObject,
    _: Sel,
    dragging_info: *mut AnyObject,
) -> NSDragOperation {
    let is_source_window = is_drag_from_this_window(this, dragging_info);
    let window_state = unsafe { get_window_state(this) };
    let position = drag_event_position(&window_state, dragging_info);
    let event =
        external_drop::payload_from_dragging_info(dragging_info).map(|payload| match payload {
            external_drop::DroppedPayload::Paths(paths) => {
                FileDropEvent::Entered { position, paths }
            }
            external_drop::DroppedPayload::Items(items) => {
                FileDropEvent::ItemsEntered { position, items }
            }
        });
    if let Some(event) = event
        && send_file_drop_event(window_state, event)
    {
        if is_source_window {
            return NSDragOperation::Move;
        }
        return NSDragOperation::Copy;
    }
    NSDragOperation::None
}

extern "C" fn dragging_updated(
    this: &AnyObject,
    _: Sel,
    dragging_info: *mut AnyObject,
) -> NSDragOperation {
    let is_source_window = is_drag_from_this_window(this, dragging_info);
    let window_state = unsafe { get_window_state(this) };
    let position = drag_event_position(&window_state, dragging_info);
    if send_file_drop_event(window_state, FileDropEvent::Pending { position }) {
        if is_source_window {
            NSDragOperation::Move
        } else {
            NSDragOperation::Copy
        }
    } else {
        NSDragOperation::None
    }
}

extern "C" fn dragging_exited(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    send_file_drop_event(window_state, FileDropEvent::Exited);
}

extern "C" fn perform_drag_operation(
    this: &AnyObject,
    _: Sel,
    dragging_info: *mut AnyObject,
) -> Bool {
    let window_state = unsafe { get_window_state(this) };
    let position = drag_event_position(&window_state, dragging_info);
    send_file_drop_event(window_state, FileDropEvent::Submit { position }).to_objc()
}

extern "C" fn conclude_drag_operation(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    send_file_drop_event(window_state, FileDropEvent::Exited);
}

fn text_drag_writer(text: &str) -> Retained<ProtocolObject<dyn NSPasteboardWriting>> {
    ProtocolObject::from_retained(NSString::from_str(text))
}

unsafe fn add_dragging_item(
    dragging_items: *mut AnyObject,
    writer: &ProtocolObject<dyn NSPasteboardWriting>,
    frame: NSRect,
    content_type: impl Fn() -> Retained<UTType> + 'static,
) {
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
    let provider = RcBlock::new(move || {
        let component = NSDraggingImageComponent::draggingImageComponentWithKey(unsafe {
            NSDraggingImageComponentIconKey
        });
        let icon = NSWorkspace::sharedWorkspace().iconForContentType(&content_type());
        unsafe { component.setContents(Some(&icon)) };
        // Component frames are relative to the item's dragging frame.
        component.setFrame(NSRect::new(NSPoint::new(0., 0.), NSSize::new(32., 32.)));
        let components = NSArray::from_slice(&[&*component]);
        unsafe { NonNull::new_unchecked(Retained::autorelease_return(components)) }
    });
    item.setDraggingFrame(frame);
    unsafe {
        item.setImageComponentsProvider(Some(&provider));
        let _: () = msg_send![dragging_items, addObject: Retained::as_ptr(&item)];
    }
}

fn synthetic_drag_button_is_pressed(button: Option<MouseButton>, pressed: NSUInteger) -> bool {
    let bit = match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Right) => 1,
        Some(MouseButton::Middle) => 2,
        Some(MouseButton::Navigate(gpui::NavigationDirection::Back)) => 3,
        Some(MouseButton::Navigate(gpui::NavigationDirection::Forward)) => 4,
        None => return false,
    };
    pressed & (1 << bit) != 0
}

async fn synthetic_drag(
    window_state: Weak<Mutex<MacWindowState>>,
    drag_id: usize,
    event: MouseMoveEvent,
    executor: BackgroundExecutor,
) {
    loop {
        executor.timer(Duration::from_millis(16)).await;
        let Some(window_state) = window_state.upgrade() else {
            break;
        };
        let mut lock = window_state.lock();
        if lock.synthetic_drag_counter != drag_id {
            break;
        }
        // Native menu tracking can consume mouse-up, leaving stale drag events replaying.
        // Check whether the original mouse button is still physically pressed before replaying.
        let pressed: NSUInteger = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
        if !synthetic_drag_button_is_pressed(event.pressed_button, pressed) {
            lock.synthetic_drag_counter += 1;
            break;
        }
        if let Some(mut callback) = lock.event_callback.take() {
            drop(lock);
            callback(PlatformInput::MouseMove(event.clone()));
            window_state.lock().event_callback = Some(callback);
        }
    }
}

/// Sends the specified FileDropEvent using `PlatformInput::FileDrop` to the window
/// state and updates the window state according to the event passed.
fn send_file_drop_event(
    window_state: Rc<Mutex<MacWindowState>>,
    file_drop_event: FileDropEvent,
) -> bool {
    let external_files_dragged = match file_drop_event {
        FileDropEvent::Entered { .. } | FileDropEvent::ItemsEntered { .. } => Some(true),
        FileDropEvent::Exited | FileDropEvent::Ended => Some(false),
        _ => None,
    };

    let mut lock = window_state.lock();
    if let Some(mut callback) = lock.event_callback.take() {
        drop(lock);
        callback(PlatformInput::FileDrop(file_drop_event));
        let mut lock = window_state.lock();
        lock.event_callback = Some(callback);
        if let Some(external_files_dragged) = external_files_dragged {
            lock.external_files_dragged = external_files_dragged;
        }
        true
    } else {
        false
    }
}

fn drag_event_position(
    window_state: &Mutex<MacWindowState>,
    dragging_info: *mut AnyObject,
) -> Point<Pixels> {
    let drag_location: NSPoint = unsafe { msg_send![dragging_info, draggingLocation] };
    convert_mouse_position(drag_location, window_state.lock().view_frame())
}

fn with_input_handler<F, R>(window: &AnyObject, f: F) -> Option<R>
where
    F: FnOnce(&mut PlatformInputHandler) -> R,
{
    let window_state = unsafe { get_window_state(window) };
    let mut lock = window_state.as_ref().lock();
    if let Some(mut input_handler) = lock.input_handler.take() {
        drop(lock);
        let result = f(&mut input_handler);
        window_state.lock().input_handler = Some(input_handler);
        Some(result)
    } else {
        None
    }
}

fn counts_as_occlusion_visible(occlusion_visible: bool, films_while_hidden: bool) -> bool {
    occlusion_visible || films_while_hidden
}

fn activation_is_redundant(
    app_active: bool,
    key: bool,
    visible: bool,
    miniaturized: bool,
    ordered_index: NSInteger,
) -> bool {
    app_active && key && visible && !miniaturized && ordered_index == 0
}

fn paces_with_metal_frames(metal_available: bool, films_while_hidden: bool) -> bool {
    metal_available && !films_while_hidden
}

fn display_id_for_screen(screen: *mut AnyObject) -> Option<CGDirectDisplayID> {
    if screen.is_null() {
        return None;
    }

    unsafe {
        let device_description: *mut AnyObject = msg_send![screen, deviceDescription];
        if device_description.is_null() {
            return None;
        }
        let screen_number_key = static_ns_string!("NSScreenNumber");
        let screen_number: *mut AnyObject =
            msg_send![device_description, objectForKey: screen_number_key];
        if screen_number.is_null() {
            return None;
        }
        let screen_number: NSUInteger = msg_send![screen_number, unsignedIntegerValue];
        Some(screen_number as CGDirectDisplayID)
    }
}

extern "C" fn blurred_view_init_with_frame(
    this: &AnyObject,
    _: Sel,
    frame: NSRect,
) -> *mut AnyObject {
    unsafe {
        let view: *mut AnyObject =
            msg_send![super(this, class!(NSVisualEffectView)), initWithFrame: frame];
        // A window-background material, whose tint and extra saturation
        // `blurred_view_update_layer` strips, leaving only the blur. `Selection`, used before,
        // has no `CABackdropLayer` on macOS 27, so nothing behind the window was blurred. (Setting
        // a material also avoids the deprecated default, `AppearanceBased`.)
        let _: () = msg_send![view, setMaterial: NSVisualEffectMaterial::UnderWindowBackground];
        // The default, but blurring what's behind the window is this view's whole purpose.
        let _: () = msg_send![view, setBlendingMode: NSVisualEffectBlendingMode::BehindWindow];
        let _: () = msg_send![view, setState: NSVisualEffectState::Active];
        view
    }
}

extern "C" fn blurred_view_update_layer(this: &AnyObject, _: Sel) {
    unsafe {
        let _: () = msg_send![super(this, class!(NSVisualEffectView)), updateLayer];
        let layer: *mut AnyObject = msg_send![this, layer];
        if !layer.is_null() {
            remove_layer_background(layer);
        }
    }
}

unsafe fn remove_layer_background(layer: *mut AnyObject) {
    unsafe {
        let _: () = msg_send![layer, setBackgroundColor: None::<&CGColor>];

        let class_name: *mut AnyObject = msg_send![layer, className];
        if msg_send![class_name, isEqualToString: ns_string("CAChameleonLayer")] {
            // Remove the desktop tinting effect.
            let _: () = msg_send![layer, setHidden: Bool::YES];
            return;
        }

        let filters: *mut AnyObject = msg_send![layer, filters];
        if !filters.is_null() {
            // Remove the increased saturation.
            // The effect of a `CAFilter` or `CIFilter` is determined by its name, and the
            // `description` reflects its name and some parameters. Currently `NSVisualEffectView`
            // uses a `CAFilter` named "colorSaturate". If one day they switch to `CIFilter`, the
            // `description` will still contain "Saturat" ("... inputSaturation = ...").
            let test_string: *mut AnyObject = ns_string("Saturat");
            let count: NSUInteger = msg_send![filters, count];
            for i in 0..count {
                let filter: *mut AnyObject = msg_send![filters, objectAtIndex: i];
                let description: *mut AnyObject = msg_send![filter, description];
                let hit: Bool = msg_send![description, containsString: test_string];
                if hit == Bool::NO {
                    continue;
                }

                let all_indices = NSRange {
                    location: 0,
                    length: count,
                };
                let indices: *mut AnyObject = msg_send![class!(NSMutableIndexSet), indexSet];
                let _: () = msg_send![indices, addIndexesInRange: all_indices];
                let _: () = msg_send![indices, removeIndex:i];
                let filtered: *mut AnyObject = msg_send![filters, objectsAtIndexes: indices];
                let _: () = msg_send![layer, setFilters: filtered];
                break;
            }
        }

        let sublayers: *mut AnyObject = msg_send![layer, sublayers];
        if !sublayers.is_null() {
            let count: NSUInteger = msg_send![sublayers, count];
            for i in 0..count {
                let sublayer: *mut AnyObject = msg_send![sublayers, objectAtIndex: i];
                remove_layer_background(sublayer);
            }
        }
    }
}

extern "C" fn add_titlebar_accessory_view_controller(
    this: &AnyObject,
    _: Sel,
    view_controller: *mut AnyObject,
) {
    unsafe {
        let _: () = msg_send![super(this, class!(NSWindow)), addTitlebarAccessoryViewController: view_controller];

        // Hide the native tab bar and set its height to 0, since we render our own.
        let accessory_view: *mut AnyObject = msg_send![view_controller, view];
        let _: () = msg_send![accessory_view, setHidden: Bool::YES];
        let mut frame: NSRect = msg_send![accessory_view, frame];
        frame.size.height = 0.0;
        let _: () = msg_send![accessory_view, setFrame: frame];
    }
}

extern "C" fn move_tab_to_new_window(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    unsafe {
        let _: () = msg_send![super(this, class!(NSWindow)), moveTabToNewWindow:ptr::null_mut::<AnyObject>()];

        let window_state = get_window_state(this);
        let mut lock = window_state.as_ref().lock();
        if let Some(mut callback) = lock.move_tab_to_new_window_callback.take() {
            drop(lock);
            callback();
            window_state.lock().move_tab_to_new_window_callback = Some(callback);
        }
    }
}

extern "C" fn merge_all_windows(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    unsafe {
        let _: () =
            msg_send![super(this, class!(NSWindow)), mergeAllWindows:ptr::null_mut::<AnyObject>()];

        let window_state = get_window_state(this);
        let mut lock = window_state.as_ref().lock();
        if let Some(mut callback) = lock.merge_all_windows_callback.take() {
            drop(lock);
            callback();
            window_state.lock().merge_all_windows_callback = Some(callback);
        }
    }
}

extern "C" fn select_next_tab(this: &AnyObject, _sel: Sel, _id: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    if let Some(mut callback) = lock.select_next_tab_callback.take() {
        drop(lock);
        callback();
        window_state.lock().select_next_tab_callback = Some(callback);
    }
}

extern "C" fn select_previous_tab(this: &AnyObject, _sel: Sel, _id: *mut AnyObject) {
    let window_state = unsafe { get_window_state(this) };
    let mut lock = window_state.as_ref().lock();
    if let Some(mut callback) = lock.select_previous_tab_callback.take() {
        drop(lock);
        callback();
        window_state.lock().select_previous_tab_callback = Some(callback);
    }
}

extern "C" fn toggle_tab_bar(this: &AnyObject, _sel: Sel, _id: *mut AnyObject) {
    unsafe {
        let _: () =
            msg_send![super(this, class!(NSWindow)), toggleTabBar:ptr::null_mut::<AnyObject>()];

        let window_state = get_window_state(this);
        place_traffic_lights(&window_state);
        let mut lock = window_state.as_ref().lock();
        if let Some(mut callback) = lock.toggle_tab_bar_callback.take() {
            drop(lock);
            callback();
            window_state.lock().toggle_tab_bar_callback = Some(callback);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};

    #[test]
    fn an_occluded_burst_keeps_frame_demand_without_polling_an_absent_link() {
        let mut mode = present_mode::PresentMode::new(true);
        let frames = Rc::new(MetalFrames::default());
        let source = FrameSource::Metal(frames.clone());
        let now = std::time::Instant::now();
        mode.after_discrete_frame(false, now);
        frames.wake();
        assert_eq!(mode.on_wake(now), present_mode::FrameRoute::DisplayLink);
        assert!(mode.wants_link());
        assert!(!watches_metal_link(&mode, &source));
        assert!(frames.demand.take());
    }

    #[test]
    fn a_filmed_window_counts_as_visible_and_paces_with_the_display_link() {
        assert!(!counts_as_occlusion_visible(false, false));
        assert!(counts_as_occlusion_visible(true, false));
        assert!(counts_as_occlusion_visible(false, true));
        assert!(paces_with_metal_frames(true, false));
        assert!(!paces_with_metal_frames(true, true));
        assert!(!paces_with_metal_frames(false, false));
        assert!(!paces_with_metal_frames(false, true));
    }

    #[test]
    fn activating_the_frontmost_key_window_of_the_active_app_reorders_nothing() {
        assert!(activation_is_redundant(true, true, true, false, 0));
        assert!(!activation_is_redundant(false, true, true, false, 0));
        assert!(!activation_is_redundant(true, false, true, false, 0));
        assert!(!activation_is_redundant(true, true, false, false, 0));
        assert!(!activation_is_redundant(true, true, true, true, 0));
        assert!(!activation_is_redundant(true, true, true, false, 1));
        assert!(!activation_is_redundant(true, true, true, false, -1));
    }

    #[test]
    fn windows_are_not_filmed_without_the_frame_tap() {
        if std::env::var_os(gpui::frame_tap::FRAME_TAP_ENV).is_none() {
            assert!(!gpui::frame_tap::films_hidden_windows());
        }
    }

    #[test]
    fn text_drag_writes_a_plain_string_item() {
        autoreleasepool(|_| {
            let pasteboard = NSPasteboard::pasteboardWithUniqueName();
            pasteboard.clearContents();
            let text = "dragged héllo 🦀";
            let writer = text_drag_writer(text);
            assert!(pasteboard.writeObjects(&NSArray::from_slice(&[&*writer])));
            let string = pasteboard
                .stringForType(unsafe { NSPasteboardTypeString })
                .expect("a plain-text item");
            assert_eq!(string.to_string(), text);
            let utf8 = pasteboard
                .stringForType(&NSString::from_str("public.utf8-plain-text"))
                .expect("a UTF-8 plain-text item");
            assert_eq!(utf8.to_string(), text);
            let _: () = unsafe { msg_send![&*pasteboard, releaseGlobally] };
        });
    }

    fn key_down(key: &'static str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn a_bound_keystroke_wins_over_its_text_command() {
        let mut dispatched = Vec::new();
        let (state, handled) = resolve_do_command(
            "deleteWordBackward:",
            DoCommandKeystroke::Pending(key_down("alt-backspace")),
            |_| panic!("a keystroke GPUI handled is not offered as a text command"),
            |key_down| {
                dispatched.push(key_down);
                Some(true)
            },
        );
        assert_eq!(dispatched, [key_down("alt-backspace")]);
        assert_eq!(state, DoCommandKeystroke::Dispatched);
        assert_eq!(handled, Some(true));

        let (state, handled) = resolve_do_command(
            "moveLeftAndModifySelection:",
            state,
            |_| panic!("a key GPUI handled offers no more commands"),
            |_| panic!("a keystroke is dispatched at most once"),
        );
        assert_eq!(state, DoCommandKeystroke::Dispatched);
        assert_eq!(handled, None);
    }

    #[test]
    fn a_key_pressed_while_composing_stays_with_the_field() {
        let mut offered = Vec::new();
        let mut state = DoCommandKeystroke::Composing;
        for selector in ["cancelOperation:", "insertNewline:"] {
            let (next, handled) = resolve_do_command(
                selector,
                state,
                |selector| {
                    offered.push(selector.to_string());
                    false
                },
                |_| panic!("a key pressed while text is marked never reaches the keymap"),
            );
            assert_eq!(handled, Some(true));
            state = next;
        }
        assert_eq!(state, DoCommandKeystroke::Composing);
        assert_eq!(offered, ["cancelOperation:", "insertNewline:"]);
    }

    #[test]
    fn a_command_sent_while_another_resolves_is_ignored() {
        let (state, handled) = resolve_do_command(
            "deleteWordBackward:",
            DoCommandKeystroke::Dispatched,
            |_| panic!("a nested command is not offered while the first one resolves"),
            |_| panic!("a nested command dispatches nothing"),
        );
        assert_eq!(state, DoCommandKeystroke::Dispatched);
        assert_eq!(handled, None);
    }

    #[test]
    fn an_unbound_keystroke_falls_back_to_every_text_command_it_maps_to() {
        let mut offered = Vec::new();
        let (state, handled) = resolve_do_command(
            "moveBackward:",
            DoCommandKeystroke::Pending(key_down("alt-up")),
            |selector| {
                offered.push(selector.to_string());
                true
            },
            |_| Some(false),
        );
        assert_eq!(state, DoCommandKeystroke::LeftToCommands);
        assert_eq!(handled, Some(true));
        let (state, handled) = resolve_do_command(
            "moveToBeginningOfParagraph:",
            state,
            |selector| {
                offered.push(selector.to_string());
                true
            },
            |_| panic!("a keystroke is dispatched at most once"),
        );
        assert_eq!(state, DoCommandKeystroke::LeftToCommands);
        assert_eq!(handled, Some(true));
        assert_eq!(offered, ["moveBackward:", "moveToBeginningOfParagraph:"]);

        let (_, handled) = resolve_do_command(
            "insertNewline:",
            DoCommandKeystroke::Pending(key_down("enter")),
            |_| false,
            |_| Some(false),
        );
        assert_eq!(handled, Some(false));
    }

    #[test]
    fn commands_for_keys_gpui_already_dispatched_only_reach_the_input_handler() {
        let mut offered = Vec::new();
        let mut state = DoCommandKeystroke::Idle;
        for selector in ["deleteWordBackward:", "moveWordRight:"] {
            let (next, handled) = resolve_do_command(
                selector,
                state,
                |selector| {
                    offered.push(selector.to_string());
                    false
                },
                |_| panic!("GPUI's bindings already saw this key"),
            );
            assert_eq!(handled, None);
            state = next;
        }
        assert_eq!(offered, ["deleteWordBackward:", "moveWordRight:"]);
    }

    #[test]
    fn display_id_for_screen_handles_missing_metadata() {
        assert_eq!(display_id_for_screen(ptr::null_mut::<AnyObject>()), None);
        autoreleasepool(|_| unsafe {
            let mut builder = ClassBuilder::new(c"GPUIDisplayIdTestScreen", class!(NSObject))
                .expect("test screen class");
            builder.add_ivar::<*mut AnyObject>(c"deviceDescription");
            builder.add_method(
                sel!(deviceDescription),
                test_screen_device_description as extern "C" fn(_, Sel) -> *mut AnyObject,
            );
            let screen: Retained<AnyObject> = msg_send![builder.register(), new];
            let description = screen
                .class()
                .instance_variable(c"deviceDescription")
                .expect("test screen description ivar")
                .load_ptr::<*mut AnyObject>(&screen);
            let screen = Retained::as_ptr(&screen).cast_mut();
            description.write(ptr::null_mut());
            assert_eq!(display_id_for_screen(screen), None);

            let dictionary: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
            description.write(Retained::as_ptr(&dictionary).cast_mut());
            assert_eq!(display_id_for_screen(screen), None);

            for display_id in [0u32, 42] {
                let number: Retained<AnyObject> =
                    msg_send![class!(NSNumber), numberWithUnsignedInt: display_id];
                let _: () = msg_send![
                    &*dictionary,
                    setObject: &*number,
                    forKey: ns_string("NSScreenNumber")
                ];
                assert_eq!(display_id_for_screen(screen), Some(display_id));
            }
        });
    }

    extern "C" fn test_screen_device_description(screen: &AnyObject, _: Sel) -> *mut AnyObject {
        unsafe {
            *screen
                .class()
                .instance_variable(c"deviceDescription")
                .expect("test screen description ivar")
                .load::<*mut AnyObject>(screen)
        }
    }
}
