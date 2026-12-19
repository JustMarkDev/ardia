use crate::types::{NativeView, NativeViewHandle, ObjectOwnership};

impl NativeView {
    pub(crate) unsafe fn adopt_retained(
        handle: NativeViewHandle,
        ownership: ObjectOwnership,
    ) -> Self {
        unsafe { Self::from_parts(handle, (!handle.is_null()).then_some(ownership)) }
    }
}
