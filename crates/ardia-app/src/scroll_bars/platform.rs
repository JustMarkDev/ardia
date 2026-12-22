use std::sync::atomic::Ordering;

use crate::scroll_bars::THIN;

pub(crate) fn can_apply() -> bool {
    false
}

pub fn set(on: bool) -> bool {
    on != THIN.swap(on, Ordering::AcqRel)
}
