use std::cell::RefCell;

use crate::ClipboardItem;

#[derive(Default)]
pub(super) struct Selection(RefCell<Option<ClipboardItem>>);

impl Selection {
    pub(super) fn read(&self) -> Option<ClipboardItem> {
        self.0.borrow().clone()
    }

    pub(super) fn write(&self, item: ClipboardItem) {
        self.0.replace(Some(item));
    }
}

#[derive(Default)]
pub(super) struct PrivateClipboard {
    pub(super) clipboard: Selection,
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(super) primary: Selection,
}
