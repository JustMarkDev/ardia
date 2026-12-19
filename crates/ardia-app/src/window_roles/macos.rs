#[path = "../window_roles.rs"]
mod shared;
pub use shared::*;

pub(crate) mod mac {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicPtr, Ordering};

    use block2::{Block, RcBlock};
    use objc2::ffi;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use objc2_foundation::NSString;
    use parking_lot::Mutex;

    use super::WindowRole;

    static ROLE_KEY: u8 = 0;
    static TITLE_KEY: u8 = 0;
    static HOOKED: Mutex<Vec<(usize, Sel, Imp)>> = Mutex::new(Vec::new());

    type Getter = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;
    type Answer = fn(*mut AnyObject) -> *mut AnyObject;

    fn marked_role(window: *mut AnyObject) -> *mut AnyObject {
        unsafe { ffi::objc_getAssociatedObject(window, std::ptr::addr_of!(ROLE_KEY).cast()) }
            .cast_mut()
    }

    fn marked_title(window: *mut AnyObject) -> *mut AnyObject {
        let marked =
            unsafe { ffi::objc_getAssociatedObject(window, std::ptr::addr_of!(TITLE_KEY).cast()) };
        if marked.is_null() {
            return std::ptr::null_mut();
        }
        let title: *mut AnyObject = unsafe { msg_send![window, title] };
        if title.is_null() {
            return title;
        }
        let length: usize = unsafe { msg_send![title, length] };
        if length == 0 {
            std::ptr::null_mut()
        } else {
            title
        }
    }

    fn answer_for_class(class: *const AnyClass, selector: Sel, answer: Answer) {
        if class.is_null() {
            return;
        }
        let mut hooked = HOOKED.lock();
        if hooked
            .iter()
            .any(|(c, s, _)| *c == class as usize && *s == selector)
        {
            return;
        }
        let method = unsafe { ffi::class_getInstanceMethod(class, selector) };
        if method.is_null() {
            return;
        }
        let Some(inherited) = (unsafe { ffi::method_getImplementation(method) }) else {
            return;
        };
        if hooked
            .iter()
            .any(|(_, _, imp)| std::ptr::fn_addr_eq(*imp, inherited))
        {
            return;
        }
        let types = unsafe { ffi::method_getTypeEncoding(method) };
        let original = Arc::new(AtomicPtr::new(inherited as *mut c_void));
        let fallback = Arc::clone(&original);
        let block = RcBlock::new(move |this: *mut AnyObject| -> *mut AnyObject {
            let answered = answer(this);
            if !answered.is_null() {
                return answered;
            }
            let ptr = fallback.load(Ordering::Acquire);
            if ptr.is_null() {
                return std::ptr::null_mut();
            }
            let getter: Getter = unsafe { std::mem::transmute(ptr) };
            unsafe { getter(this, selector) }
        });
        let raw_block: *const Block<dyn Fn(*mut AnyObject) -> *mut AnyObject> = &*block;
        let answered: Imp =
            unsafe { ffi::imp_implementationWithBlock(raw_block.cast_mut().cast()) };
        let added = unsafe { ffi::class_addMethod(class.cast_mut(), selector, answered, types) };
        if !added.as_bool()
            && let Some(previous) = unsafe { ffi::method_setImplementation(method, answered) }
            && !std::ptr::fn_addr_eq(previous, answered)
        {
            original.store(previous as *mut c_void, Ordering::Release);
        }
        hooked.push((class as usize, selector, answered));
    }

    pub fn mark(window: *mut AnyObject, role: WindowRole) {
        if window.is_null() {
            return;
        }
        let value: Retained<NSString> = NSString::from_str(role.subrole());
        unsafe {
            ffi::objc_setAssociatedObject(
                window,
                std::ptr::addr_of!(ROLE_KEY).cast(),
                Retained::as_ptr(&value).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        answer_for_class(
            unsafe { ffi::object_getClass(window) },
            sel!(accessibilitySubrole),
            marked_role,
        );
    }

    pub fn answer_own_title(window: *mut AnyObject) {
        if window.is_null() {
            return;
        }
        let marked = NSString::from_str("title");
        unsafe {
            ffi::objc_setAssociatedObject(
                window,
                std::ptr::addr_of!(TITLE_KEY).cast(),
                Retained::as_ptr(&marked).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        answer_for_class(
            unsafe { ffi::object_getClass(window) },
            sel!(accessibilityTitle),
            marked_title,
        );
    }

    pub fn subrole(window: *mut AnyObject) -> Option<String> {
        if window.is_null() {
            return None;
        }
        let value: Option<Retained<NSString>> = unsafe { msg_send![window, accessibilitySubrole] };
        value.map(|v| v.to_string())
    }

    pub fn accessibility_title(window: *mut AnyObject) -> Option<String> {
        if window.is_null() {
            return None;
        }
        let value: Option<Retained<NSString>> = unsafe { msg_send![window, accessibilityTitle] };
        value.map(|v| v.to_string())
    }
}
