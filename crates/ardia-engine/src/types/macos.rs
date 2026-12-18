use std::ffi::c_void;

use super::{NativeView, NativeWindow, NativeWindowHandle, ObjectOwnership};

impl NativeView {
    pub(crate) fn live_object(&self) -> Option<*mut c_void> {
        self.ownership.map(|_| self.handle.as_ptr())
    }
}

impl NativeWindow {
    pub(crate) unsafe fn adopt_retained(
        handle: NativeWindowHandle,
        ownership: ObjectOwnership,
    ) -> Self {
        Self {
            handle,
            ownership: (!handle.is_null()).then_some(ownership),
        }
    }

    pub(crate) fn live_object(&self) -> Option<*mut c_void> {
        self.ownership.map(|_| self.handle.as_ptr())
    }
}
