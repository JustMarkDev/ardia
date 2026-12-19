use std::ffi::c_void;

use crate::types::{NativeView, NativeWindow, NativeWindowHandle, ObjectOwnership};

impl NativeView {
    pub(crate) fn live_object(&self) -> Option<*mut c_void> {
        self.is_owned().then(|| self.handle().as_ptr())
    }
}

impl NativeWindow {
    pub(crate) unsafe fn adopt_retained(
        handle: NativeWindowHandle,
        ownership: ObjectOwnership,
    ) -> Self {
        unsafe { Self::from_parts(handle, (!handle.is_null()).then_some(ownership)) }
    }

    pub(crate) fn live_object(&self) -> Option<*mut c_void> {
        self.is_owned().then(|| self.handle().as_ptr())
    }
}
