#![cfg(any(target_os = "linux", target_os = "windows", test))]

use super::{DownloadThrottle, Duration, Instant, SwitchEvent, UpdateChannel};

pub(crate) fn later_on(
    coordinator: &std::sync::Weak<crate::coordinator::AppCoordinator>,
    after: Duration,
    job: impl FnOnce() + Send + 'static,
) -> bool {
    match coordinator.upgrade() {
        Some(coordinator) => {
            coordinator.later_under("updater", crate::counted::token(), after, move |_| job())
        }
        None => {
            log::debug!("[updater] no app to run an update step on");
            false
        }
    }
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub(crate) fn pending_offer(version: String, downloaded: bool) -> ardia_ui::host::PendingUpdate {
    if downloaded {
        ardia_ui::host::PendingUpdate::ready(version)
    } else {
        ardia_ui::host::PendingUpdate::available(version)
    }
}

pub(crate) fn deliver_desktop_progress(
    active_session: Option<u64>,
    session: u64,
    channel: UpdateChannel,
    version: String,
    received: u64,
    total: u64,
) {
    if channel != crate::updater::current_channel() || active_session != Some(session) {
        return;
    }
    let shown = crate::updater::display_version(&version);
    crate::updater::set_pending(Some(ardia_ui::host::PendingUpdate::downloading(
        shown.clone(),
        received,
        (total > 0).then_some(total),
    )));
    crate::updater::note_later(SwitchEvent::Downloading {
        channel,
        version: Some(shown),
    });
    crate::updater::settle_now();
    crate::updater::notify_updates();
}

pub(crate) fn desktop_progress_reporter(
    coordinator: std::sync::Weak<crate::coordinator::AppCoordinator>,
    channel: UpdateChannel,
    active_session: impl Fn() -> Option<u64> + Clone + Send + 'static,
) -> impl FnMut(&str, u64, u64) + Send + 'static {
    let mut throttle = DownloadThrottle::default();
    let mut session = None;
    move |version: &str, received: u64, total: u64| {
        let Some(id) = session.or_else(|| {
            let id = active_session()?;
            session = Some(id);
            Some(id)
        }) else {
            return;
        };
        let expected = (total > 0).then_some(total);
        if let Some((got, exp)) = throttle.record_total(received, expected, Instant::now()) {
            let version = version.to_owned();
            let active_session = active_session.clone();
            later_on(&coordinator, Duration::ZERO, move || {
                deliver_desktop_progress(
                    active_session(),
                    id,
                    channel,
                    version,
                    got,
                    exp.unwrap_or(0),
                )
            });
        }
    }
}

pub(crate) fn note_desktop_up_to_date(newer_than_latest: bool, session: u64) {
    crate::updater::note_later(SwitchEvent::NotFound { newer_than_latest });
    crate::updater::note_later(SwitchEvent::finished(false, Some(session)));
}

pub(crate) fn note_desktop_ready(channel: UpdateChannel, version: &str, session: u64) {
    crate::updater::note_later(SwitchEvent::Ready {
        channel,
        version: Some(crate::updater::display_version(version)),
    });
    crate::updater::note_later(SwitchEvent::finished(false, Some(session)));
}

pub(crate) fn retire_desktop_ready() {
    crate::updater::note_later(SwitchEvent::RetireReady);
    crate::updater::settle_now();
    crate::updater::notify_updates();
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DesktopLabels {
    pub platform: &'static str,
    pub downloads: &'static str,
    pub download_failures: &'static str,
    pub check_failures: &'static str,
    pub checks: &'static str,
}

pub(crate) fn note_desktop_failed(
    labels: DesktopLabels,
    downloading: bool,
    description: String,
    session: u64,
) {
    ardia_telemetry::counts::count(if downloading {
        labels.download_failures
    } else {
        labels.check_failures
    });
    log::warn!(
        "[updater] the {} update check failed: {description}",
        labels.platform
    );
    if crate::updater::pending_update().is_some_and(|pending| pending.in_progress()) {
        crate::updater::set_pending(None);
    }
    crate::updater::note_later(SwitchEvent::finished(true, Some(session)));
}
