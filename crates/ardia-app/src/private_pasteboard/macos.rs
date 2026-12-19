use std::sync::OnceLock;

use objc2::ffi::{class_getClassMethod, method_setImplementation};
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::NSString;

use crate::private_pasteboard::{PRIVATE_NAME, private_name, redirected};

type NamedBoard = unsafe extern "C-unwind" fn(&AnyClass, Sel, *mut AnyObject) -> *mut AnyObject;

static ORIGINAL_NAMED: OnceLock<usize> = OnceLock::new();

fn named_board(class: &AnyClass, name: &str) -> *mut AnyObject {
    let Some(original) = ORIGINAL_NAMED.get() else {
        return std::ptr::null_mut();
    };
    let original: NamedBoard = unsafe { std::mem::transmute::<usize, NamedBoard>(*original) };
    let name = NSString::from_str(name);
    unsafe {
        original(
            class,
            sel!(pasteboardWithName:),
            (&*name as *const NSString).cast_mut().cast(),
        )
    }
}

extern "C-unwind" fn general_board(class: &AnyClass, _: Sel) -> *mut AnyObject {
    match private_name() {
        Some(name) => named_board(class, name),
        None => std::ptr::null_mut(),
    }
}

extern "C-unwind" fn board_with_name(
    class: &AnyClass,
    _: Sel,
    name: *mut AnyObject,
) -> *mut AnyObject {
    let asked = if name.is_null() {
        None
    } else {
        let text: *mut NSString = name.cast();
        Some(unsafe { &*text }.to_string())
    };
    match asked.as_deref().and_then(redirected) {
        Some(private) => named_board(class, private),
        None => {
            let Some(original) = ORIGINAL_NAMED.get() else {
                return std::ptr::null_mut();
            };
            let original: NamedBoard =
                unsafe { std::mem::transmute::<usize, NamedBoard>(*original) };
            unsafe { original(class, sel!(pasteboardWithName:), name) }
        }
    }
}

pub fn isolate(name: String) -> bool {
    if PRIVATE_NAME.set(name).is_err() {
        return private_name().is_some();
    }
    let Some(class) = AnyClass::get(c"NSPasteboard") else {
        return false;
    };
    let named = unsafe { class_getClassMethod(class, sel!(pasteboardWithName:)) };
    let general = unsafe { class_getClassMethod(class, sel!(generalPasteboard)) };
    if named.is_null() || general.is_null() {
        return false;
    }
    let named_imp: Imp = unsafe {
        std::mem::transmute::<NamedBoard, Imp>(
            board_with_name
                as extern "C-unwind" fn(&AnyClass, Sel, *mut AnyObject) -> *mut AnyObject,
        )
    };
    let general_imp: Imp = unsafe {
        std::mem::transmute::<extern "C-unwind" fn(&AnyClass, Sel) -> *mut AnyObject, Imp>(
            general_board,
        )
    };
    let Some(original) = (unsafe { method_setImplementation(named, named_imp) }) else {
        return false;
    };
    if ORIGINAL_NAMED.set(original as usize).is_err() {
        return false;
    }
    unsafe { method_setImplementation(general, general_imp) };
    let board: *mut AnyObject = unsafe { msg_send![class, generalPasteboard] };
    if board.is_null() {
        return false;
    }
    let name: *mut NSString = unsafe { msg_send![board, name] };
    !name.is_null() && Some(unsafe { &*name }.to_string().as_str()) == private_name()
}
