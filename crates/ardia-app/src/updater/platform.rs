pub const STARTS_ON_LAUNCH: bool = false;
pub(crate) fn prepare_install() {}
pub fn reject_prewarm() {}
pub fn stop_prewarm() {}
pub fn can_offer_restart(_backend: Option<&Sparkle>) -> bool {
    crate::updater::pending_update().is_some_and(|pending| pending.downloaded)
}

pub fn attach(_coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {}
pub fn held_update_dropped() {}
pub fn remember_install_failure(_build: u64) {}
pub fn after_launch(_coordinator: &crate::coordinator::AppCoordinator) {}
pub fn flush_settings(_wait_at_most: std::time::Duration) -> bool {
    true
}
pub fn channel_switched(_channel: super::UpdateChannel) {}
pub fn short_version() -> Option<String> {
    Some(crate::cli::current_app_version())
}
pub fn build_channel() -> super::UpdateChannel {
    super::channel_of_version(&crate::cli::current_app_version())
}
pub fn info_string(_key: &str) -> Option<String> {
    None
}
pub fn info_string_peek(key: &str) -> Option<String> {
    info_string(key)
}
pub fn default_string(_key: &str) -> Option<String> {
    None
}
pub fn set_default_string(_key: &str, _value: &str) {}
pub fn default_bool(_key: &str) -> bool {
    false
}
pub fn set_default_bool(_key: &str, _on: bool) {}
pub fn show_not_set_up() {}
pub fn retry_after(_after: std::time::Duration) {}
pub fn later(_after: std::time::Duration, _job: impl FnOnce() + Send + 'static) {}
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}
pub fn read_feed(
    build: String,
    channel: super::UpdateChannel,
    generation: u64,
    _feed: String,
    _allowed: Vec<String>,
) {
    super::staged_checked(build, channel, generation, Ok(None))
}
pub fn set_default_integer(_key: &str, _value: i64) {}

pub struct Sparkle;

impl Sparkle {
    pub fn available() -> bool {
        false
    }
    pub fn start() -> Option<Sparkle> {
        None
    }
    pub fn automatic_checks(&self) -> bool {
        false
    }
    pub fn automatic_downloads(&self) -> bool {
        false
    }
    pub fn set_automatic(&self, _on: bool) {}
    pub fn can_check(&self) -> bool {
        true
    }
    pub fn session_in_progress(&self) -> bool {
        false
    }
    pub fn current_session(&self) -> Option<u64> {
        None
    }
    pub fn last_check_ms(&self) -> Option<f64> {
        None
    }
    pub fn check(&self) {}
    pub fn check_in_background(&self) {}
    pub fn feed_url(&self) -> Option<String> {
        None
    }
    pub fn has_ready_reply(&self) -> bool {
        false
    }
    pub fn retry_termination(&self) -> bool {
        false
    }
    pub fn dismiss_ready_for_channel_switch(&self, _channel: super::UpdateChannel) {}
    pub fn install(&self) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "desktop/mod.rs"]
mod desktop;
#[cfg(test)]
pub(super) use desktop::progress;
