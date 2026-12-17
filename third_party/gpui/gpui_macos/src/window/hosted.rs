use super::{
    MacWindowState, WINDOW_STATE_IVAR, drop_window_state,
    native_views::{
        route_key_down, route_make_first_responder, route_perform_key_equivalent, route_send_event,
    },
    sync_fullscreen_backdrop, window_did_change_key_status, window_did_change_occlusion_state,
    window_did_change_screen, window_did_end_sheet, window_did_move, window_did_resize,
    window_state_if_set,
};
use crate::ns_string;
use block2::RcBlock;
use objc2::{
    class, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSColor, NSView, NSWindow};
use parking_lot::Mutex;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    mem,
    ptr::{self, NonNull},
    rc::{Rc, Weak},
    sync::{OnceLock, atomic::Ordering},
};

fn notifications() -> [(&'static str, Sel); 10] {
    [
        ("NSWindowDidResizeNotification", sel!(windowDidResize:)),
        ("NSWindowDidMoveNotification", sel!(windowDidMove:)),
        (
            "NSWindowDidChangeScreenNotification",
            sel!(windowDidChangeScreen:),
        ),
        (
            "NSWindowDidBecomeKeyNotification",
            sel!(windowDidBecomeKey:),
        ),
        (
            "NSWindowDidResignKeyNotification",
            sel!(windowDidResignKey:),
        ),
        (
            "NSWindowDidChangeOcclusionStateNotification",
            sel!(windowDidChangeOcclusionState:),
        ),
        (
            "NSWindowDidEnterFullScreenNotification",
            sel!(syncFullscreenBackdrop:),
        ),
        (
            "NSWindowDidExitFullScreenNotification",
            sel!(syncFullscreenBackdrop:),
        ),
        ("NSWindowDidEndSheetNotification", sel!(windowDidEndSheet:)),
        ("NSWindowWillCloseNotification", sel!(windowWillClose:)),
    ]
}

thread_local! {
    static HOSTED_WINDOWS: RefCell<Vec<(usize, Weak<Mutex<MacWindowState>>)>> = const { RefCell::new(Vec::new()) };
    static PENDING_HOST_CHROME: RefCell<Vec<(usize, u64, Chrome)>> = const { RefCell::new(Vec::new()) };
    static NEXT_CHROME_RESTORE: Cell<u64> = const { Cell::new(0) };
}

fn park_pending_chrome(window: usize, chrome: Chrome) -> u64 {
    let token = NEXT_CHROME_RESTORE.with(|next| {
        let token = next.get().wrapping_add(1);
        next.set(token);
        token
    });
    PENDING_HOST_CHROME.with_borrow_mut(|pending| {
        if let Some((_, held_token, _)) = pending.iter_mut().find(|(addr, _, _)| *addr == window) {
            *held_token = token;
        } else {
            pending.push((window, token, chrome));
        }
    });
    token
}

fn take_pending_chrome(window: usize, token: Option<u64>) -> Option<Chrome> {
    PENDING_HOST_CHROME.with_borrow_mut(|pending| {
        let index = pending.iter().position(|(addr, held_token, _)| {
            *addr == window && token.is_none_or(|token| token == *held_token)
        })?;
        Some(pending.remove(index).2)
    })
}

#[derive(Clone, Copy)]
pub(super) enum NextMethod {
    Own(Imp),
    Superclass(&'static AnyClass),
}

pub(super) unsafe fn patch_method(
    window: &NSWindow,
    selector: Sel,
    make_imp: fn(NextMethod) -> Imp,
) -> bool {
    static PATCHED: Mutex<Vec<(&AnyClass, Sel)>> = Mutex::new(Vec::new());
    let class: &'static AnyClass = unsafe { msg_send![window, class] };
    let mut patched = PATCHED.lock();
    if patched.contains(&(class, selector)) {
        return true;
    }
    let Some(method) = class.instance_method(selector) else {
        return false;
    };
    if let Some(superclass) = class.superclass()
        && superclass
            .instance_method(selector)
            .is_some_and(|above| ptr::eq(above, method))
    {
        let ours = make_imp(NextMethod::Superclass(superclass));
        let types = unsafe { ffi::method_getTypeEncoding(method) };
        if !unsafe { ffi::class_addMethod(ptr::from_ref(class).cast_mut(), selector, ours, types) }
            .as_bool()
        {
            unsafe { ffi::imp_removeBlock(ours) };
            return false;
        }
    } else {
        let ours = make_imp(NextMethod::Own(method.implementation()));
        unsafe { method.set_implementation(ours) };
    }
    patched.push((class, selector));
    true
}

fn layout_imp(next: NextMethod) -> Imp {
    type Layout = unsafe extern "C-unwind" fn(*mut AnyObject, Sel);
    let block = RcBlock::new(move |this: *mut AnyObject| {
        super::layout_writes::with_window_layout(this as usize, || match next {
            NextMethod::Own(original) => unsafe {
                mem::transmute::<Imp, Layout>(original)(this, sel!(layoutIfNeeded));
            },
            NextMethod::Superclass(superclass) => unsafe {
                let _: () = msg_send![super(this, superclass), layoutIfNeeded];
            },
        });
    });
    unsafe { ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) }
}

fn update_constraints_imp(next: NextMethod) -> Imp {
    type UpdateConstraints = unsafe extern "C-unwind" fn(*mut AnyObject, Sel);
    let block = RcBlock::new(move |this: *mut AnyObject| {
        super::layout_writes::with_window_layout(this as usize, || match next {
            NextMethod::Own(original) => unsafe {
                mem::transmute::<Imp, UpdateConstraints>(original)(
                    this,
                    sel!(updateConstraintsIfNeeded),
                );
            },
            NextMethod::Superclass(superclass) => unsafe {
                let _: () = msg_send![super(this, superclass), updateConstraintsIfNeeded];
            },
        });
    });
    unsafe { ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) }
}

pub(super) unsafe fn prepare(window: *mut AnyObject) -> anyhow::Result<()> {
    anyhow::ensure!(
        window_state(window).is_none(),
        "this NSWindow already hosts a GPUI window"
    );
    let window = unsafe { &*window.cast::<NSWindow>() };
    anyhow::ensure!(
        unsafe { patch_method(window, sel!(layoutIfNeeded), layout_imp) },
        "could not guard the host NSWindow layout pass"
    );
    let _ = unsafe {
        patch_method(
            window,
            sel!(updateConstraintsIfNeeded),
            update_constraints_imp,
        )
    };
    Ok(())
}

fn observer_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let name = c"GPUIHostedWindowObserver";
        let Some(mut builder) = ClassBuilder::new(name, class!(NSObject)) else {
            return AnyClass::get(name).unwrap_or(class!(NSObject));
        };
        builder.add_ivar::<*mut c_void>(WINDOW_STATE_IVAR);
        unsafe {
            builder.add_method(
                sel!(windowDidResize:),
                window_did_resize as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidMove:),
                window_did_move as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidChangeScreen:),
                window_did_change_screen as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidBecomeKey:),
                window_did_change_key_status as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidResignKey:),
                window_did_change_key_status as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidChangeOcclusionState:),
                window_did_change_occlusion_state as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(syncFullscreenBackdrop:),
                window_did_change_fullscreen as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowDidEndSheet:),
                window_did_end_sheet as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(windowWillClose:),
                window_will_close as extern "C" fn(_, Sel, *mut AnyObject),
            );
            builder.add_method(sel!(dealloc), dealloc_observer as extern "C" fn(_, Sel));
        }
        builder.register()
    })
}

pub(super) struct Host {
    window: Retained<NSWindow>,
    state: Weak<Mutex<MacWindowState>>,
    view: Option<Retained<NSView>>,
    observer: Option<Retained<AnyObject>>,
    chrome: Option<Chrome>,
}

struct Chrome {
    opaque: bool,
    background: Retained<NSColor>,
}

pub(super) struct Detached {
    window: Retained<NSWindow>,
    view: Option<Retained<NSView>>,
    chrome: Option<Chrome>,
    pending_chrome: Option<u64>,
}

impl Host {
    pub(super) unsafe fn attach(
        window_state: &Rc<Mutex<MacWindowState>>,
        window: *mut AnyObject,
        view: *mut AnyObject,
    ) -> Self {
        let window = unsafe { Retained::retain(window.cast::<NSWindow>()) }
            .expect("a hosted GPUI window needs its host NSWindow");
        let view = unsafe { Retained::retain(view.cast::<NSView>()) }
            .expect("a hosted GPUI window needs its GPUI view");
        let observer: Retained<AnyObject> = unsafe { msg_send![observer_class(), new] };
        unsafe {
            observer
                .class()
                .instance_variable(WINDOW_STATE_IVAR)
                .expect("hosted window observer state ivar")
                .load_ptr::<*mut c_void>(&observer)
                .write(Rc::into_raw(window_state.clone()).cast_mut().cast());
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            for (name, selector) in notifications() {
                let _: () = msg_send![
                    center,
                    addObserver: &*observer,
                    selector: selector,
                    name: ns_string(name),
                    object: &*window
                ];
            }
        }
        let address = Retained::as_ptr(&window) as usize;
        HOSTED_WINDOWS.with_borrow_mut(|windows| {
            windows.retain(|(_, state)| state.strong_count() > 0);
            windows.push((address, Rc::downgrade(window_state)));
        });
        let chrome = take_pending_chrome(address, None);
        Self {
            window,
            state: Rc::downgrade(window_state),
            view: Some(view),
            observer: Some(observer),
            chrome,
        }
    }

    pub(super) fn save_chrome(&mut self) {
        if self.chrome.is_none() && self.observer.is_some() {
            let address = Retained::as_ptr(&self.window) as usize;
            self.chrome = take_pending_chrome(address, None).or_else(|| {
                Some(Chrome {
                    opaque: self.window.isOpaque(),
                    background: self.window.backgroundColor(),
                })
            });
        }
    }

    pub(super) fn detach(&mut self) -> Option<Detached> {
        let observer = self.observer.take()?;
        unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, removeObserver: &*observer];
            drop_window_state(&observer);
        }
        let _ = HOSTED_WINDOWS.try_with(|windows| {
            windows
                .borrow_mut()
                .retain(|(_, state)| !state.ptr_eq(&self.state) && state.strong_count() > 0)
        });
        Some(Detached {
            window: self.window.clone(),
            view: self.view.take(),
            chrome: self.chrome.take(),
            pending_chrome: None,
        })
    }
}

impl Detached {
    pub(super) fn defer_chrome_restore(&mut self) {
        if let Some(chrome) = self.chrome.take() {
            let address = Retained::as_ptr(&self.window) as usize;
            self.pending_chrome = Some(park_pending_chrome(address, chrome));
        }
    }

    pub(super) fn restore_chrome(&mut self) {
        let chrome = self.chrome.take().or_else(|| {
            let token = self.pending_chrome.take()?;
            let address = Retained::as_ptr(&self.window) as usize;
            take_pending_chrome(address, Some(token))
        });
        if let Some(chrome) = chrome {
            self.window.setOpaque(chrome.opaque);
            self.window.setBackgroundColor(Some(&chrome.background));
        }
    }

    pub(super) fn finish(
        mut self,
        views: impl IntoIterator<Item = Retained<NSView>>,
        host_closed: bool,
    ) {
        let views = self
            .view
            .take()
            .into_iter()
            .chain(views)
            .collect::<Vec<_>>();
        if !host_closed {
            unsafe {
                let responder: *mut AnyObject = msg_send![&*self.window, firstResponder];
                let is_view: bool =
                    !responder.is_null() && msg_send![responder, isKindOfClass: class!(NSView)];
                if is_view
                    && views
                        .iter()
                        .any(|view| msg_send![responder, isDescendantOf: &**view])
                {
                    let _: Bool = msg_send![
                        &*self.window,
                        makeFirstResponder: ptr::null_mut::<AnyObject>()
                    ];
                }
            }
        }
        for view in views.iter().rev() {
            view.removeFromSuperview();
        }
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        if let Some(token) = self.pending_chrome.take() {
            let address = Retained::as_ptr(&self.window) as usize;
            let _ = PENDING_HOST_CHROME.try_with(|pending| {
                pending
                    .borrow_mut()
                    .retain(|(addr, held_token, _)| !(*addr == address && *held_token == token));
            });
        }
    }
}

pub(super) fn window_state(native_window: *mut AnyObject) -> Option<Rc<Mutex<MacWindowState>>> {
    HOSTED_WINDOWS.with_borrow(|windows| {
        windows
            .iter()
            .find(|(window, _)| *window == native_window as usize)
            .and_then(|(_, state)| state.upgrade())
    })
}

extern "C" fn window_did_change_fullscreen(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    if let Some(window_state) = unsafe { window_state_if_set(this) } {
        window_state.lock().invalidate_geometry_cache();
        sync_fullscreen_backdrop(&window_state);
    }
}

extern "C" fn window_will_close(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    let Some(window_state) = (unsafe { window_state_if_set(this) }) else {
        return;
    };
    let close_callback = {
        let mut lock = window_state.lock();
        lock.closed.store(true, Ordering::Release);
        lock.exit_gesture_mode();
        lock.stop_display_link();
        lock.stop_deferred_presents();
        lock.close_callback.take()
    };
    super::native_views::cancel_pending(&window_state);
    if let Some(callback) = close_callback {
        callback();
    }
}

extern "C" fn dealloc_observer(this: &AnyObject, _: Sel) {
    unsafe {
        drop_window_state(this);
        let _: () = msg_send![super(this, class!(NSObject)), dealloc];
    }
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn send_event(
    window: NonNull<c_void>,
    event: NonNull<c_void>,
    call_super: impl FnOnce(),
) {
    let window = window.cast::<AnyObject>();
    unsafe {
        route_send_event(
            window.as_ref(),
            window_state(window.as_ptr()),
            event.as_ptr().cast(),
            call_super,
        )
    }
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn make_first_responder(
    window: NonNull<c_void>,
    responder: Option<NonNull<c_void>>,
    call_super: impl FnOnce() -> bool,
) -> bool {
    let window = window.cast::<AnyObject>();
    let responder = responder.map_or(ptr::null_mut(), |responder| responder.as_ptr().cast());
    unsafe {
        route_make_first_responder(
            window.as_ref(),
            window_state(window.as_ptr()),
            responder,
            || Bool::new(call_super()),
        )
    }
    .as_bool()
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn perform_key_equivalent(
    window: NonNull<c_void>,
    event: NonNull<c_void>,
    call_super: impl FnOnce() -> bool,
) -> bool {
    let window = window.cast::<AnyObject>();
    unsafe {
        route_perform_key_equivalent(
            window.as_ref(),
            window_state(window.as_ptr()),
            event.as_ptr().cast(),
            || Bool::new(call_super()),
        )
    }
    .as_bool()
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn key_down(window: NonNull<c_void>, event: NonNull<c_void>, call_super: impl FnOnce()) {
    let window = window.cast::<AnyObject>();
    unsafe {
        route_key_down(
            window.as_ref(),
            window_state(window.as_ptr()),
            event.as_ptr().cast(),
            call_super,
        )
    }
}
