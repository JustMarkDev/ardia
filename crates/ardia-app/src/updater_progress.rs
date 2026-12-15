use std::time::{Duration, Instant};

use ardia_ui::host::{SwitchPhase, UpdateChannel, UpdaterReport};

pub const SWITCH_RETRY_EVERY: Duration = Duration::from_secs(1);
pub const SWITCH_RETRY_LIMIT: u32 = 1800;
pub const PROGRESS_MIN_BYTES: u64 = 256 * 1024;
pub const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchStep {
    Start,
    Waiting,
    Idle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchRetry {
    scheduled: bool,
    retries: u32,
}

impl SwitchRetry {
    pub fn next(&mut self, step: SwitchStep, stopped: bool) -> Option<Duration> {
        if step != SwitchStep::Waiting {
            self.retries = 0;
            return None;
        }
        if stopped || self.scheduled || self.retries >= SWITCH_RETRY_LIMIT {
            return None;
        }
        self.retries += 1;
        self.scheduled = true;
        Some(SWITCH_RETRY_EVERY)
    }

    pub fn fired(&mut self) {
        self.scheduled = false;
    }

    pub fn gave_up(&self) -> bool {
        self.retries >= SWITCH_RETRY_LIMIT
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchCheck {
    phase: Option<SwitchPhase>,
    channel: Option<UpdateChannel>,
    version: Option<String>,
    user_asked: bool,
    resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchEvent {
    Switched(UpdateChannel),
    ManualStarted(UpdateChannel),
    Started,
    Found(String),
    Downloading {
        channel: UpdateChannel,
        version: Option<String>,
    },
    Installing {
        channel: UpdateChannel,
        version: Option<String>,
    },
    Ready {
        channel: UpdateChannel,
        version: Option<String>,
    },
    RetireReady,
    NotFound {
        newer_than_latest: bool,
    },
    Finished {
        failed: bool,
        session: Option<u64>,
    },
    ManualCheck,
}

impl SwitchEvent {
    pub fn finished(failed: bool, session: Option<u64>) -> Self {
        Self::Finished { failed, session }
    }
}

impl SwitchCheck {
    pub fn pending(&self) -> bool {
        matches!(
            self.phase,
            Some(SwitchPhase::Waiting | SwitchPhase::Checking)
        )
    }

    pub fn user_asked(&self) -> bool {
        self.user_asked
    }

    pub fn take_resume(&mut self) -> bool {
        std::mem::take(&mut self.resume) && self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn waiting(&self) -> bool {
        self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn starts_now(&mut self, sparkle_busy: bool) -> bool {
        let resumed = self.take_resume();
        (resumed || self.waiting()) && !sparkle_busy
    }

    pub fn step(&mut self, sparkle_busy: bool) -> SwitchStep {
        if self.starts_now(sparkle_busy) {
            SwitchStep::Start
        } else if self.waiting() {
            SwitchStep::Waiting
        } else {
            SwitchStep::Idle
        }
    }

    pub fn handle(&mut self, event: SwitchEvent) {
        match event {
            SwitchEvent::Switched(channel) => {
                *self = SwitchCheck {
                    phase: Some(SwitchPhase::Waiting),
                    channel: Some(channel),
                    ..SwitchCheck::default()
                };
            }
            SwitchEvent::ManualStarted(channel) => {
                if self.phase == Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Checking);
                    self.channel = Some(channel);
                    self.user_asked = true;
                } else if self.phase == Some(SwitchPhase::Checking) {
                    self.user_asked = true;
                } else {
                    *self = SwitchCheck {
                        phase: Some(SwitchPhase::Checking),
                        channel: Some(channel),
                        user_asked: true,
                        ..SwitchCheck::default()
                    };
                }
            }
            SwitchEvent::Started => {
                if self.phase == Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Checking);
                }
            }
            SwitchEvent::Found(version) => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(SwitchPhase::Found);
                    self.version = Some(version);
                }
            }
            SwitchEvent::Downloading { channel, version } => {
                if self.phase != Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Downloading);
                    self.channel = Some(self.channel.unwrap_or(channel));
                    if version.is_some() {
                        self.version = version;
                    }
                }
            }
            SwitchEvent::Installing { channel, version } => {
                if self.phase != Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Installing);
                    self.channel = Some(self.channel.unwrap_or(channel));
                    if version.is_some() {
                        self.version = version;
                    }
                }
            }
            SwitchEvent::Ready { channel, version } => {
                if self.phase != Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Ready);
                    self.channel = Some(self.channel.unwrap_or(channel));
                    if version.is_some() {
                        self.version = version;
                    }
                }
            }
            SwitchEvent::RetireReady => {
                if self.phase == Some(SwitchPhase::Ready) {
                    self.phase = None;
                    self.version = None;
                }
            }
            SwitchEvent::NotFound { newer_than_latest } => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(if newer_than_latest {
                        SwitchPhase::NewerThanLatest
                    } else {
                        SwitchPhase::UpToDate
                    });
                }
            }
            SwitchEvent::Finished { failed, .. } => {
                if matches!(
                    self.phase,
                    Some(
                        SwitchPhase::Checking | SwitchPhase::Downloading | SwitchPhase::Installing
                    )
                ) {
                    self.phase = failed.then_some(SwitchPhase::Failed);
                } else if self.phase == Some(SwitchPhase::Waiting) {
                    self.resume = true;
                }
            }
            SwitchEvent::ManualCheck => {
                if self.pending() {
                    self.user_asked = true;
                } else {
                    *self = SwitchCheck::default();
                }
            }
        }
    }

    pub fn report(&self) -> Option<UpdaterReport> {
        Some(UpdaterReport {
            phase: self.phase?,
            channel: self.channel?,
            version: self.version.clone(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct DownloadThrottle {
    expected: Option<u64>,
    received: u64,
    last_bytes: u64,
    last_percent: Option<u8>,
    last_at: Option<Instant>,
    emitted: bool,
}

impl DownloadThrottle {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn set_expected(&mut self, expected: Option<u64>, now: Instant) -> (u64, Option<u64>) {
        self.expected = expected.filter(|&total| total > 0);
        self.last_bytes = self.received;
        self.last_percent = self
            .expected
            .map(|total| ((self.received.min(total).saturating_mul(100)) / total) as u8);
        self.last_at = Some(now);
        self.emitted = true;
        (self.received, self.expected)
    }

    pub fn add_bytes(&mut self, delta: u64, now: Instant) -> Option<(u64, Option<u64>)> {
        let next = self.received.saturating_add(delta);
        self.record_total(next, self.expected, now)
    }

    pub fn record_total(
        &mut self,
        received: u64,
        expected: Option<u64>,
        now: Instant,
    ) -> Option<(u64, Option<u64>)> {
        self.received = received;
        if let Some(total) = expected.filter(|&total| total > 0) {
            self.expected = Some(total);
        }
        let percent = self
            .expected
            .map(|total| ((self.received.min(total).saturating_mul(100)) / total) as u8);
        let reached_total = self
            .expected
            .is_some_and(|total| self.received >= total && self.last_bytes < total);
        let percent_step = match (percent, self.last_percent) {
            (Some(next), Some(prev)) => next != prev,
            (Some(_), None) => true,
            _ => false,
        };
        let bytes_step = self.received.saturating_sub(self.last_bytes) >= PROGRESS_MIN_BYTES;
        let time_step = self
            .last_at
            .is_none_or(|at| now.saturating_duration_since(at) >= PROGRESS_MIN_INTERVAL);
        if !self.emitted || reached_total || percent_step || bytes_step || time_step {
            self.emitted = true;
            self.last_bytes = self.received;
            self.last_percent = percent;
            self.last_at = Some(now);
            Some((self.received, self.expected))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ExtractThrottle {
    last_percent: Option<u8>,
    last_at: Option<Instant>,
    emitted: bool,
}

impl ExtractThrottle {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn record(&mut self, progress: f64, now: Instant) -> Option<f32> {
        if !progress.is_finite() {
            return None;
        }
        let clamped = (progress as f32).clamp(0.0, 1.0);
        let percent = (clamped * 100.0).round() as u8;
        let percent_step = self.last_percent.is_none_or(|prev| prev != percent);
        let finished = clamped >= 1.0 && self.last_percent != Some(100);
        let time_step = self
            .last_at
            .is_none_or(|at| now.saturating_duration_since(at) >= PROGRESS_MIN_INTERVAL);
        if !self.emitted || finished || percent_step || time_step {
            self.emitted = true;
            self.last_percent = Some(percent);
            self.last_at = Some(now);
            Some(clamped)
        } else {
            None
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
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

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn pending_offer(version: String, downloaded: bool) -> ardia_ui::host::PendingUpdate {
    if downloaded {
        ardia_ui::host::PendingUpdate::ready(version)
    } else {
        ardia_ui::host::PendingUpdate::available(version)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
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

#[cfg(any(target_os = "linux", target_os = "windows"))]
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
            crate::updater::platform::later_on(&coordinator, Duration::ZERO, move || {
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

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn note_desktop_up_to_date(newer_than_latest: bool, session: u64) {
    crate::updater::note_later(SwitchEvent::NotFound { newer_than_latest });
    crate::updater::note_later(SwitchEvent::finished(false, Some(session)));
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn note_desktop_ready(channel: UpdateChannel, version: &str, session: u64) {
    crate::updater::note_later(SwitchEvent::Ready {
        channel,
        version: Some(crate::updater::display_version(version)),
    });
    crate::updater::note_later(SwitchEvent::finished(false, Some(session)));
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn retire_desktop_ready() {
    crate::updater::note_later(SwitchEvent::RetireReady);
    crate::updater::settle_now();
    crate::updater::notify_updates();
}

#[cfg(target_os = "linux")]
pub(crate) const DESKTOP_LABELS: (&str, &str, &str, &str, &str) = (
    "Linux",
    "linux_update_downloads",
    "linux_update_download_failures",
    "linux_update_check_failures",
    "linux_update_checks",
);

#[cfg(windows)]
pub(crate) const DESKTOP_LABELS: (&str, &str, &str, &str, &str) = (
    "Windows",
    "windows_update_downloads",
    "windows_update_download_failures",
    "windows_update_check_failures",
    "windows_update_checks",
);

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn note_desktop_failed(downloading: bool, description: String, session: u64) {
    ardia_telemetry::counts::count(if downloading {
        DESKTOP_LABELS.2
    } else {
        DESKTOP_LABELS.3
    });
    log::warn!(
        "[updater] the {} update check failed: {description}",
        DESKTOP_LABELS.0
    );
    if crate::updater::pending_update().is_some_and(|pending| pending.in_progress()) {
        crate::updater::set_pending(None);
    }
    crate::updater::note_later(SwitchEvent::finished(true, Some(session)));
}
