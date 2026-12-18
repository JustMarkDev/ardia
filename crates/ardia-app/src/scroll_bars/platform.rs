use std::sync::atomic::Ordering;

use super::THIN;

pub(super) fn can_apply() -> bool {
    true
}

pub fn set(on: bool) -> bool {
    on != THIN.swap(on, Ordering::AcqRel)
}
