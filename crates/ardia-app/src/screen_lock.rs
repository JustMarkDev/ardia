use std::sync::Arc;

use ardia_state::Action;
use ardia_state::windows::CommandBarState;
use ardia_ui::omnibox::key_loss::{BarKeyLoss, open_bars};
use gpui::App;

use crate::coordinator::{AppCoordinator, ShellEffect};

pub fn install(coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    observe(move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.effect(ShellEffect::ScreenLocked);
        }
    });
}

pub fn locked(coordinator: &AppCoordinator, cx: &mut App) {
    let bars = open_bars(&coordinator.store().snapshot());
    let close = cx.default_global::<BarKeyLoss>().screen_locked(&bars);
    for window in close {
        coordinator.dispatch_quietly(Action::SetCommandBar {
            window,
            state: CommandBarState::default(),
        });
    }
}

cfg_select! {
    target_os = "macos" => {
        fn observe(locked: impl Fn() + 'static) {
            use crate::note_center::{Center, Queue, observe_forever};
            let block =
                block2::RcBlock::new(move |_: std::ptr::NonNull<objc2::runtime::AnyObject>| locked());
            observe_forever(
                Center::Distributed,
                "com.apple.screenIsLocked",
                Queue::Main,
                &block,
            );
        }
    }
    _ => {
        fn observe(_locked: impl Fn() + 'static) {}
    }
}
