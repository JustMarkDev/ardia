use super::{NativeView, NativeViewHandle, ObjectOwnership};

impl NativeView {
    pub(crate) unsafe fn adopt_retained(
        handle: NativeViewHandle,
        ownership: ObjectOwnership,
    ) -> Self {
        Self {
            handle,
            ownership: (!handle.is_null()).then_some(ownership),
        }
    }
}
