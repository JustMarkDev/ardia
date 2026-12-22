use std::sync::Arc;

use ardia_ui::host::UpdateChannel;
use parking_lot::Mutex;

#[derive(Clone, Default)]
pub(super) struct SharedChannel(Arc<Mutex<Option<UpdateChannel>>>);

impl SharedChannel {
    pub(super) fn set(&self, channel: UpdateChannel) {
        *self.0.lock() = Some(channel);
    }

    pub(super) fn get(&self) -> Option<UpdateChannel> {
        *self.0.lock()
    }
}

pub(crate) fn channel_for_reports() -> impl Fn() -> Option<&'static str> + Send + 'static {
    let channel = super::CHANNEL.with(Clone::clone);
    move || channel.get().map(channel_name)
}

pub(super) fn saved_channel() -> UpdateChannel {
    chosen_channel(
        super::platform::default_string(super::CHANNEL_DEFAULTS_KEY).as_deref(),
        super::platform::build_channel,
    )
}

pub fn display_version(version: &str) -> String {
    let Some(at) = version.rfind("-nightly.") else {
        return version.to_owned();
    };
    let number = &version[at + "-nightly.".len()..];
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return version.to_owned();
    }
    format!("{} Nightly {number}", &version[..at])
}

pub fn channel_of_version(version: &str) -> UpdateChannel {
    match version.rsplit_once("-nightly.") {
        Some((_, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            UpdateChannel::Nightly
        }
        _ => UpdateChannel::Stable,
    }
}

pub fn chosen_channel(saved: Option<&str>, build: impl FnOnce() -> UpdateChannel) -> UpdateChannel {
    saved.and_then(channel_named).unwrap_or_else(build)
}

pub fn remember_build_channel(
    build: UpdateChannel,
    saved: impl Fn(&str) -> Option<String>,
    save: impl Fn(&str, &str),
) {
    if saved(super::CHANNEL_DEFAULTS_KEY).is_none() {
        save(super::CHANNEL_DEFAULTS_KEY, channel_name(build));
    }
}

pub fn channel_named(name: &str) -> Option<UpdateChannel> {
    match name {
        "stable" => Some(UpdateChannel::Stable),
        "nightly" => Some(UpdateChannel::Nightly),
        _ => None,
    }
}

pub fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "stable",
        UpdateChannel::Nightly => "nightly",
    }
}

pub fn feed_configured(feed: &str, key: &str) -> bool {
    let feed = feed.trim();
    let scheme = feed
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("https" | "http")) && !key.trim().is_empty()
}

pub fn allowed_channels(channel: UpdateChannel) -> &'static [&'static str] {
    match channel {
        UpdateChannel::Nightly => &["nightly"],
        UpdateChannel::Stable => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_wait_for_the_saved_channel_and_follow_switches_across_threads() {
        let report = channel_for_reports();
        assert_eq!(report(), None);
        super::super::CHANNEL.with(|current| {
            current.set(chosen_channel(Some("nightly"), || UpdateChannel::Stable));
            std::thread::scope(|scope| {
                assert_eq!(scope.spawn(&report).join().unwrap(), Some("nightly"));
                current.set(UpdateChannel::Stable);
                assert_eq!(scope.spawn(&report).join().unwrap(), Some("stable"));
            });
        });
    }
}
