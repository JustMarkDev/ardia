use std::path::PathBuf;
use std::sync::Arc;

use ardia_state::downloads::DownloadFailureReason;
use serde_json::{Value, json};

pub const ID_PREFIX: &str = "wk-download-";
pub const STAGING_PREFIX: &str = ".ardia-download-";

pub type Reporter = Arc<dyn Fn(String, Value) + Send + Sync>;
pub type Answer = Box<dyn FnOnce(Option<PathBuf>, bool) + Send>;
pub type Resolver = Arc<dyn Fn(String, Answer) + Send + Sync>;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

#[cfg(target_os = "macos")]
pub use platform::{
    FileIdentity, adopt, answer_waiting_destinations, identity, mark_downloaded, place_checked,
    release_private_hosts,
};
pub use platform::{command, count, install};

pub fn handles(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Pausing,
    Paused,
    Resuming,
    Finished,
    Failed(Option<DownloadFailureReason>),
    Cancelled,
}

impl Phase {
    pub fn is_done(self) -> bool {
        matches!(self, Phase::Finished | Phase::Failed(_) | Phase::Cancelled)
    }

    pub fn is_paused(self) -> bool {
        matches!(self, Phase::Pausing | Phase::Paused | Phase::Resuming)
    }

    pub fn state(self) -> &'static str {
        match self {
            Phase::Running | Phase::Pausing | Phase::Paused | Phase::Resuming => "downloading",
            Phase::Finished => "finished",
            Phase::Failed(_) => "failed",
            Phase::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeStep {
    Now,
    AfterPause,
    Ignore,
}

pub fn resume_step(phase: Phase) -> ResumeStep {
    match phase {
        Phase::Paused => ResumeStep::Now,
        Phase::Pausing => ResumeStep::AfterPause,
        _ => ResumeStep::Ignore,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PauseSettled {
    pub detach: bool,
    pub paused: bool,
    pub resume: bool,
    pub keeps_resume_data: bool,
}

pub fn pause_settled(phase: Phase, ours: bool, queued: bool) -> PauseSettled {
    let pausing = phase == Phase::Pausing;
    PauseSettled {
        detach: ours,
        paused: pausing,
        resume: pausing && queued,
        keeps_resume_data: matches!(phase, Phase::Pausing | Phase::Paused),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn report_json(
    id: &str,
    url: &str,
    filename: &str,
    path: &str,
    phase: Phase,
    received: i64,
    total: i64,
    speed: f64,
    mime_type: &str,
    profile: &str,
    private: bool,
    staging: Option<&str>,
    start_time: f64,
) -> Value {
    let mut report = json!({
        "id": id, "url": url, "filename": filename, "path": path, "state": phase.state(),
        "paused": phase.is_paused(), "received": received as f64, "total": total as f64,
        "speed": speed, "mimeType": mime_type, "profile": profile, "offTheRecord": private,
        "staging": staging, "startTime": start_time,
    });
    if let Phase::Failed(Some(reason)) = phase {
        report["failureReason"] = json!(reason);
    }
    report
}

pub fn placed_candidates(final_path: &std::path::Path) -> impl Iterator<Item = PathBuf> + '_ {
    let stem = final_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = final_path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = final_path.parent().map(PathBuf::from).unwrap_or_default();
    (0..=9999).map(move |n| {
        let name = if n == 0 {
            final_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        folder.join(name)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeSource {
    ResumeData,
    Restart(String),
}

pub fn resume_source(has_resume_data: bool, url: &str) -> Option<ResumeSource> {
    if has_resume_data {
        return Some(ResumeSource::ResumeData);
    }
    url::Url::parse(url)
        .ok()
        .map(|parsed| ResumeSource::Restart(parsed.to_string()))
}

pub fn quarantine_url(url: &str) -> Option<String> {
    let mut parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https" | "ftp") {
        return None;
    }
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    Some(parsed.to_string())
}

#[cfg(test)]
mod tests;
