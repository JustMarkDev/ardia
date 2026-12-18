use std::cell::{Cell, RefCell};

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, sel};

const WINDOW_FOR_ORDERING_TYPES: &[u8] = b"@16@0:8";

type WindowForOrdering = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;

thread_local! {
    static BLOCKED: RefCell<Vec<(usize, Weak<AnyObject>)>> = const { RefCell::new(Vec::new()) };
    static SKIPPED: Cell<bool> = const { Cell::new(false) };
    static ORIGINAL: Cell<Option<Imp>> = const { Cell::new(None) };
    static TRIED: Cell<bool> = const { Cell::new(false) };
}

fn installed() -> bool {
    if !TRIED.replace(true) {
        ORIGINAL.set(install_hook());
        if ORIGINAL.get().is_none() {
            log::info!(
                "AppKit's window raise can't be held here, so windows go see-through instead"
            );
        }
    }
    ORIGINAL.get().is_some()
}

fn install_hook() -> Option<Imp> {
    let class: &AnyClass = class!(NSWindow);
    let selector = sel!(_windowForOrdering);
    let method = class.instance_method(selector)?;
    let types = unsafe { objc2::ffi::method_getTypeEncoding(method) };
    if types.is_null()
        || unsafe { std::ffi::CStr::from_ptr(types) }.to_bytes() != WINDOW_FOR_ORDERING_TYPES
    {
        return None;
    }
    let original = method.implementation();
    let block = RcBlock::new(move |this: *mut AnyObject| -> *mut AnyObject {
        if blocked(this) {
            SKIPPED.set(true);
            return std::ptr::null_mut();
        }
        let call: WindowForOrdering = unsafe { std::mem::transmute(original) };
        unsafe { call(this, sel!(_windowForOrdering)) }
    });
    let ours = unsafe { objc2::ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) };
    unsafe { method.set_implementation(ours) };
    Some(original)
}

fn blocked(this: *mut AnyObject) -> bool {
    if this.is_null() || objc2::MainThreadMarker::new().is_none() {
        return false;
    }
    BLOCKED
        .try_with(|blocked| {
            blocked.try_borrow().is_ok_and(|blocked| {
                blocked
                    .iter()
                    .any(|(pointer, window)| *pointer == this as usize && window.load().is_some())
            })
        })
        .unwrap_or(false)
}

pub(super) fn block(windows: &[Retained<AnyObject>]) -> bool {
    if !installed() {
        return false;
    }
    SKIPPED.set(false);
    BLOCKED.with(|blocked| {
        blocked.borrow_mut().extend(
            windows
                .iter()
                .map(|w| (Retained::as_ptr(w) as usize, Weak::from_retained(w))),
        )
    });
    true
}

pub(super) fn allow() -> bool {
    BLOCKED.with(|blocked| blocked.borrow_mut().clear());
    SKIPPED.replace(false)
}
