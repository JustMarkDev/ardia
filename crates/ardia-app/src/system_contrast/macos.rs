use std::sync::Weak;

use crate::coordinator::{AppCoordinator, ShellEffect};

pub(super) fn display_options() -> ardia_ui::look::DisplayOptions {
    ardia_ui::look::DisplayOptions {
        increase_contrast: increase_contrast(),
        reduce_transparency: reduce_transparency(),
    }
}

fn increase_contrast() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldIncreaseContrast] }
}

fn reduce_transparency() -> bool {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    unsafe { objc2::msg_send![&*workspace, accessibilityDisplayShouldReduceTransparency] }
}

pub(super) fn reduce_motion() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceMotion] }
}

pub(super) fn observe(weak: Weak<AppCoordinator>) {
    use crate::note_center::{Center, Queue, observe_forever};
    let changed = move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.effect(ShellEffect::DisplayOptions(display_options()));
            coordinator.effect(ShellEffect::SystemReduceMotion(reduce_motion()));
        }
    };
    let block =
        block2::RcBlock::new(move |_: std::ptr::NonNull<objc2::runtime::AnyObject>| changed());
    observe_forever(
        Center::Workspace,
        "NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification",
        Queue::Main,
        &block,
    );
}
