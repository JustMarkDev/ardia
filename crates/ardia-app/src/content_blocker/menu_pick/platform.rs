use crate::content_blocker::menu_pick::RightPress;
use crate::coordinator::AppCoordinator;

pub(crate) fn pointer_in_view(
    _view: ardia_engine::NativeViewHandle,
    _press: Option<RightPress>,
) -> Option<([f64; 2], [f64; 2], bool)> {
    None
}

pub fn watch_menu_picks(_me: std::sync::Weak<AppCoordinator>) {}
