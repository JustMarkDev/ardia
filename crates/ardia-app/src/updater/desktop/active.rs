use std::sync::Arc;

use ardia_ui::host::UpdateChannel;

use crate::coordinator::AppCoordinator;

#[path = "mod.rs"]
mod desktop;
pub(crate) use desktop::*;

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "linux.rs")]
mod driver;

use driver::ActiveDriver;

pub(crate) type Sparkle = DesktopSparkle<ActiveDriver>;

pub const STARTS_ON_LAUNCH: bool = true;
pub(crate) fn prepare_install() {}
pub fn reject_prewarm() {}
pub fn stop_prewarm() {}
pub fn can_offer_restart(_backend: Option<&Sparkle>) -> bool {
    crate::updater::pending_update().is_some_and(|pending| pending.downloaded)
}

pub fn attach(coordinator: &Arc<AppCoordinator>) {
    attach_desktop(coordinator);
}

pub fn held_update_dropped() {
    held_update_dropped_with::<ActiveDriver>();
}

pub fn remember_install_failure(build: u64) {
    remember_install_failure_with::<ActiveDriver>(build);
}

pub fn after_launch(coordinator: &AppCoordinator) {
    after_launch_with::<ActiveDriver>(coordinator);
}

pub fn channel_switched(channel: UpdateChannel) {
    channel_switched_with::<ActiveDriver>(channel);
}

pub fn info_string(key: &str) -> Option<String> {
    info_string_with::<ActiveDriver>(key, false)
}

pub fn info_string_peek(key: &str) -> Option<String> {
    info_string_with::<ActiveDriver>(key, true)
}

#[cfg(all(test, windows))]
pub(crate) use driver::{INSTALL_FAILED_KEY, attach_for_test, deliver, held_for_quit};
