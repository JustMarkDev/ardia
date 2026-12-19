pub mod paths;
#[cfg(all(test, target_os = "macos"))]
mod tests;

use std::collections::{HashMap, HashSet};

use ardia_state::BrowserState;
use ardia_state::downloads::{Download, DownloadState};
use ardia_telemetry::Consent;
use parking_lot::Mutex;
use serde_json::{Value, json};

use paths::{Placed, join, last_of, parent_of};

pub const MAX_UPLOAD_PATHS: usize = 64;
pub const MAX_PATH_BYTES: usize = paths::MAX_PATH_BYTES;
pub const DEFAULT_ARM_SECONDS: u64 = 120;
pub const MAX_ARM_SECONDS: u64 = 600;
pub const MAX_ARMS: usize = 16;
const MAX_KEPT_ARMS: usize = 64;
const MAX_ID_BYTES: usize = 64;
const UPLOAD_RETENTION: f64 = 1800.0;
const KEEP_ENDED: f64 = 600.0;
const KEEP_HANDOFF: f64 = 3600.0;
const UPLOAD_COPIES: f64 = 1800.0;
const STAGED_HANDOFF: f64 = 3600.0;
const MARGIN: f64 = 60.0;
const AWAITING_SECONDS: f64 = 120.0;
const PICKER_SECONDS: f64 = 20.0;
const MAX_AWAITING: usize = 256;
const PLACE_TRIES: usize = 8;
const STAGING_MARKS: [&str; 2] = ["/.ardia-", "/download-staging/"];

pub const UNSUPPORTED: &str =
    "Answering file panels for the ardia command needs Ardia on macOS for now.";

pub fn supported() -> bool {
    ardia_platform::OsKind::current().is_mac()
}

pub fn now_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Upload,
    Download,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub download_id: String,
    pub state: &'static str,
    pub path: Option<String>,
    pub bytes: f64,
    pub reason: Option<String>,
    pub source_left: bool,
    pub source_left_at: Option<String>,
}

impl Progress {
    fn view(&self) -> Value {
        let bytes = if self.bytes.is_finite() && self.bytes.fract() == 0.0 {
            json!(self.bytes as i64)
        } else {
            json!(self.bytes)
        };
        let mut row = json!({
            "downloadId": self.download_id,
            "state": self.state,
            "path": self.path,
            "bytes": bytes,
        });
        if let Some(reason) = &self.reason {
            row["reason"] = json!(reason);
        }
        if self.source_left {
            row["sourceLeft"] = json!(true);
        }
        if let Some(at) = &self.source_left_at {
            row["sourceLeftAt"] = json!(at);
        }
        row
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub engine_tab: u64,
    pub count: i32,
    pub origin: String,
}

struct Arm {
    id: String,
    kind: Kind,
    tab: Option<String>,
    window: Option<String>,
    document: Option<Document>,
    paths: Vec<String>,
    staged: Vec<String>,
    upload_folder: Option<String>,
    folder: bool,
    once: bool,
    armed_at: f64,
    expires_at: f64,
    state: &'static str,
    reason: Option<String>,
    landed: Vec<String>,
    staging_folders: Vec<String>,
    staged_names: HashMap<String, String>,
    claims: HashMap<String, String>,
    answered: u64,
    last_answered_at: f64,
    forgotten: bool,
    engine_profile: Option<String>,
    profile_dir: Option<String>,
    before: HashSet<String>,
    deadline: f64,
    open: bool,
    ended_at: Option<f64>,
    answered_seen: u64,
    failure_seen: bool,
    downloads: Vec<Progress>,
    consent: Option<Consent>,
    cleared: bool,
    untracked: bool,
}

impl Arm {
    fn active(&self) -> bool {
        self.state == "armed"
    }

    fn in_staging(&self, path: &str) -> bool {
        self.staging_folders.contains(&parent_of(path))
    }

    fn end(
        &mut self,
        state: &'static str,
        reason: Option<&str>,
        now: f64,
        purge: &mut Vec<String>,
    ) {
        let unused = self.answered == 0;
        self.state = state;
        self.reason = reason.map(str::to_owned);
        self.expires_at = now;
        if unused && let Some(folder) = self.upload_folder.take() {
            purge.push(folder);
        }
    }

    fn stop_tracking(&mut self, now: f64) {
        if self.open {
            self.open = false;
            self.ended_at = Some(now);
        }
    }

    fn may_forget(&self, for_room: bool, now: f64) -> bool {
        if self.active() || self.upload_folder.is_some() || !self.claims.is_empty() {
            return false;
        }
        if !self.staging_folders.is_empty() && now - self.last_answered_at < KEEP_HANDOFF {
            return false;
        }
        for_room || now - self.expires_at > KEEP_ENDED
    }

    fn tracked_for(&self) -> f64 {
        let keep = match self.kind {
            Kind::Upload => UPLOAD_COPIES,
            Kind::Download => STAGED_HANDOFF,
        };
        KEEP_ENDED.max(keep + MARGIN)
    }

    fn view(&self) -> Value {
        let last = self.downloads.last();
        let state = match (self.kind, last) {
            (Kind::Download, Some(last)) => last.state,
            (Kind::Download, None) if matches!(self.state, "answered" | "claimed") => "downloading",
            _ => self.state,
        };
        let mut view = json!({
            "arm": self.id,
            "kind": self.kind.key(),
            "tab": self.tab,
            "once": self.once,
            "state": state,
            "armedAt": self.armed_at * 1000.0,
            "expiresAt": self.expires_at * 1000.0,
            "answered": self.answered,
        });
        match self.kind {
            Kind::Upload => {
                view["paths"] = json!(self.paths);
                view["chosen"] = json!(self.landed);
            }
            Kind::Download => {
                view["path"] = json!(self.paths.first());
                view["folder"] = json!(self.folder);
                view["downloads"] =
                    Value::Array(self.downloads.iter().map(Progress::view).collect());
            }
        }
        if let Some(reason) = &self.reason {
            view["reason"] = json!(reason);
        }
        view
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub reason: String,
    pub path: Option<String>,
    pub arm: Option<String>,
}

impl Refusal {
    fn new(reason: &str) -> Self {
        Self {
            reason: reason.into(),
            path: None,
            arm: None,
        }
    }

    fn at(reason: &str, path: &str) -> Self {
        Self {
            path: Some(path.into()),
            ..Self::new(reason)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub id: String,
    pub kind: Kind,
    pub tab: Option<String>,
    pub window: Option<String>,
    pub document: Option<Document>,
    pub paths: Vec<String>,
    pub once: bool,
    pub seconds: u64,
    pub engine_profile: Option<String>,
    pub profile_dir: Option<String>,
    pub before: HashSet<String>,
    pub consent: Option<Consent>,
}

pub struct Staged {
    spec: Spec,
    resolved: Vec<String>,
    folder: bool,
    upload_folder: Option<String>,
    staged: Vec<String>,
    ttl: f64,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(folder) = self.upload_folder.take() {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

pub fn stage(spec: Spec, upload_root: Option<&str>) -> Result<Staged, Refusal> {
    let id_ok = !spec.id.is_empty()
        && spec.id.len() <= MAX_ID_BYTES
        && spec
            .id
            .chars()
            .all(|c| matches!(c, 'a'..='f' | '0'..='9' | '-'));
    if !id_ok {
        return Err(Refusal::new("badId"));
    }
    let upload = spec.kind == Kind::Upload;
    let document_ok = spec.document.as_ref().is_some_and(|d| !d.origin.is_empty());
    if upload && (spec.tab.is_none() || spec.window.is_none() || !document_ok) {
        return Err(Refusal::new("noTab"));
    }
    if spec.paths.is_empty()
        || spec.paths.len() > MAX_UPLOAD_PATHS
        || (!upload && spec.paths.len() != 1)
    {
        return Err(Refusal::new("badPaths"));
    }
    let ttl = spec.seconds.clamp(1, MAX_ARM_SECONDS) as f64;
    let mut resolved = Vec::new();
    let mut folder = false;
    for path in &spec.paths {
        let canonical = if upload {
            paths::chosen_path(path)
        } else {
            paths::download_target(path).map(|(target, is_folder)| {
                folder = is_folder;
                target
            })
        };
        resolved.push(canonical.map_err(|reason| Refusal::at(reason, path))?);
    }
    if !upload && !folder && !spec.once {
        return Err(Refusal::new("onceForFile"));
    }
    let mut staged = Staged {
        spec,
        resolved,
        folder,
        upload_folder: None,
        staged: Vec::new(),
        ttl,
    };
    if upload {
        let Some(root) = upload_root.filter(|root| paths::private_folder(root)) else {
            return Err(Refusal::new("stagingFailed"));
        };
        let dir = join(root, &staged.spec.id);
        if paths::make_dir(&dir, 0o700).is_err() {
            return Err(Refusal::new("badId"));
        }
        staged.upload_folder = Some(dir.clone());
        for (i, path) in staged.resolved.iter().enumerate() {
            let copy = paths::stage_upload(path, &join(&dir, &i.to_string()))
                .map_err(|reason| Refusal::at(reason, path))?;
            staged.staged.push(copy);
        }
    }
    Ok(staged)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelAsk {
    pub save: bool,
    pub multiple: bool,
    pub files: bool,
    pub message: bool,
    pub accessory: bool,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settle {
    pub arm: String,
    pub download: String,
    pub path: String,
}

pub type Count = (&'static str, u64, Option<Consent>);

pub struct Outcome<T> {
    pub value: T,
    pub counts: Vec<Count>,
    purge: Vec<String>,
    empty_staging: Vec<String>,
}

impl<T> Outcome<T> {
    fn of(value: T) -> Self {
        Self {
            value,
            counts: Vec::new(),
            purge: Vec::new(),
            empty_staging: Vec::new(),
        }
    }

    pub fn finish(self) -> (T, Vec<Count>) {
        for folder in self.purge {
            let _ = std::fs::remove_dir_all(folder);
        }
        for folder in self.empty_staging {
            paths::remove_empty_dir(&folder);
        }
        (self.value, self.counts)
    }
}

struct Awaiting {
    since: f64,
    profile: String,
    taken: bool,
    start_time: f64,
}

#[derive(Default)]
struct Book {
    arms: Vec<Arm>,
    generation: u64,
    by_download: HashMap<String, String>,
    settling: HashSet<String>,
    awaiting: HashMap<String, Awaiting>,
    copy_deadlines: HashMap<String, f64>,
    root_swept: bool,
}

impl Book {
    fn named(&mut self, id: &str) -> Option<&mut Arm> {
        self.arms.iter_mut().find(|a| a.id == id && !a.forgotten)
    }

    fn tracked(&mut self, id: &str) -> Option<&mut Arm> {
        self.arms.iter_mut().find(|a| a.id == id)
    }

    fn sweep(&mut self, now: f64, purge: &mut Vec<String>) {
        let expired: Vec<String> = self
            .copy_deadlines
            .iter()
            .filter(|(_, deadline)| **deadline <= now)
            .map(|(folder, _)| folder.clone())
            .collect();
        for folder in expired {
            self.copy_deadlines.remove(&folder);
            purge.push(folder);
        }
        for arm in self.arms.iter_mut().filter(|a| !a.forgotten) {
            if arm.active() && now >= arm.expires_at {
                arm.end("expired", None, now, purge);
            }
            if !arm.active()
                && arm.answered > 0
                && now - arm.last_answered_at > UPLOAD_RETENTION
                && let Some(folder) = arm.upload_folder.take()
            {
                self.copy_deadlines.remove(&folder);
                purge.push(folder);
            }
        }
        for arm in self.arms.iter_mut().filter(|a| !a.forgotten) {
            if arm.may_forget(false, now) {
                arm.forgotten = true;
            }
        }
        while self.arms.iter().filter(|a| !a.forgotten).count() > MAX_KEPT_ARMS {
            let Some(oldest) = self
                .arms
                .iter_mut()
                .find(|a| !a.forgotten && a.may_forget(true, now))
            else {
                break;
            };
            oldest.forgotten = true;
        }
        for arm in &mut self.arms {
            if arm.open && now >= arm.deadline {
                arm.stop_tracking(now);
            }
        }
        let by_download = &mut self.by_download;
        self.arms.retain(|arm| {
            let busy = arm.downloads.iter().any(|d| d.state == "downloading");
            let done = arm.forgotten
                && !arm.open
                && !busy
                && arm
                    .ended_at
                    .is_none_or(|ended| now - ended > arm.tracked_for());
            if done {
                for d in &arm.downloads {
                    by_download.remove(&d.download_id);
                }
            }
            !done
        });
    }

    fn account(&mut self, now: f64, counts: &mut Vec<Count>) {
        for arm in self
            .arms
            .iter_mut()
            .filter(|a| !a.forgotten && !a.untracked)
        {
            if arm.answered > arm.answered_seen {
                if arm.kind == Kind::Upload {
                    counts.push((
                        "cli_files_uploads_answered",
                        arm.answered - arm.answered_seen,
                        arm.consent.clone(),
                    ));
                }
                arm.answered_seen = arm.answered;
            }
            if arm.state == "failed" && !arm.failure_seen {
                arm.failure_seen = true;
                counts.push(("cli_files_arm_failures", 1, arm.consent.clone()));
            }
            if !arm.active() {
                arm.stop_tracking(now);
            }
        }
    }

    fn disarm(
        &mut self,
        ids: Option<&[String]>,
        purge_copies: bool,
        now: f64,
        purge: &mut Vec<String>,
        empty_staging: &mut Vec<String>,
    ) -> u64 {
        self.sweep(now, purge);
        if ids.is_none() {
            self.generation += 1;
        }
        let mut cleared = 0;
        for arm in self.arms.iter_mut().filter(|a| !a.forgotten) {
            if ids.is_some_and(|ids| !ids.contains(&arm.id)) {
                continue;
            }
            if arm.active() {
                arm.end("cleared", None, now, purge);
                cleared += 1;
            }
            if purge_copies && let Some(folder) = arm.upload_folder.take() {
                self.copy_deadlines.remove(&folder);
                purge.push(folder);
            }
            if purge_copies && arm.claims.is_empty() {
                empty_staging.extend(arm.staging_folders.iter().cloned());
            }
        }
        cleared
    }

    fn awaiting(&mut self, now: f64, profile: &str) -> bool {
        self.drop_stale(now);
        self.awaiting
            .values()
            .any(|a| !a.taken && a.profile == profile && now - a.since <= PICKER_SECONDS)
    }

    fn drop_stale(&mut self, now: f64) {
        self.awaiting
            .retain(|_, a| now - a.since <= AWAITING_SECONDS);
    }

    fn take_target(&mut self, now: f64, profile: &str, started_no_earlier_ms: f64) -> bool {
        self.drop_stale(now);
        let floor = started_no_earlier_ms.floor();
        let oldest = self
            .awaiting
            .iter()
            .filter(|(_, a)| {
                !a.taken
                    && a.profile == profile
                    && now - a.since <= PICKER_SECONDS
                    && a.start_time >= 0.0
                    && a.start_time >= floor
            })
            .min_by(|x, y| x.1.since.total_cmp(&y.1.since))
            .map(|(id, _)| id.clone());
        match oldest.and_then(|id| self.awaiting.get_mut(&id)) {
            Some(entry) => {
                entry.taken = true;
                true
            }
            None => false,
        }
    }
}

#[derive(Default)]
pub struct FileArms {
    book: Mutex<Book>,
}

pub struct PanelPlace<'a> {
    pub state: &'a BrowserState,
    pub window: &'a str,
    pub tab: Option<&'a str>,
    pub fallback_root: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chooser<'a> {
    pub tab: &'a str,
    pub engine_tab: u64,
    pub window: Option<&'a str>,
    pub multiple: bool,
    pub files: bool,
    pub origin: &'a str,
    pub documents: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChooserMatch {
    Answer,
    OtherFrame,
    Navigated,
    Moved,
}

fn match_chooser(arm: &Arm, tab: &ardia_state::tabs::Tab, chooser: &Chooser<'_>) -> ChooserMatch {
    if arm.window.as_deref() != Some(tab.window_id.as_str()) {
        return ChooserMatch::Moved;
    }
    if chooser.window.is_none() || arm.window.as_deref() != chooser.window {
        return ChooserMatch::Moved;
    }
    let Some(document) = &arm.document else {
        return ChooserMatch::Navigated;
    };
    if document.engine_tab != chooser.engine_tab || document.count != chooser.documents {
        return ChooserMatch::Navigated;
    }
    if chooser.origin.is_empty() || chooser.origin != document.origin {
        return ChooserMatch::OtherFrame;
    }
    ChooserMatch::Answer
}

impl FileArms {
    pub fn generation(&self) -> u64 {
        self.book.lock().generation
    }

    pub fn sweep_root_once(&self, root: &str) {
        let first = {
            let mut book = self.book.lock();
            !std::mem::replace(&mut book.root_swept, true)
        };
        if first {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    pub fn register(
        &self,
        mut staged: Staged,
        generation: u64,
        now: f64,
    ) -> Outcome<Result<Value, Refusal>> {
        let mut out = Outcome::of(Err(Refusal::new("stopped")));
        let mut book = self.book.lock();
        book.sweep(now, &mut out.purge);
        let spec = &staged.spec;
        let upload = spec.kind == Kind::Upload;
        let refused = if generation != book.generation {
            Some(Refusal::new("stopped"))
        } else if book.arms.iter().any(|a| a.id == spec.id) {
            Some(Refusal::new("badId"))
        } else {
            let live: Vec<&Arm> = book
                .arms
                .iter()
                .filter(|a| !a.forgotten && a.active())
                .collect();
            let busy = live
                .iter()
                .find(|a| upload && a.kind == Kind::Upload && a.tab.is_some() && a.tab == spec.tab);
            if let Some(busy) = busy {
                Some(Refusal {
                    arm: Some(busy.id.clone()),
                    ..Refusal::new("tabBusy")
                })
            } else if live.len() >= MAX_ARMS {
                Some(Refusal::new("tooMany"))
            } else {
                None
            }
        };
        if let Some(refusal) = refused {
            out.value = Err(refusal);
            drop(book);
            drop(staged);
            return out;
        }
        let spec = staged.spec.clone();
        let arm = Arm {
            id: spec.id,
            kind: spec.kind,
            tab: spec.tab,
            window: spec.window,
            document: spec.document,
            paths: std::mem::take(&mut staged.resolved),
            staged: std::mem::take(&mut staged.staged),
            upload_folder: staged.upload_folder.take(),
            folder: staged.folder,
            once: spec.once,
            armed_at: now,
            expires_at: now + staged.ttl,
            state: "armed",
            reason: None,
            landed: Vec::new(),
            staging_folders: Vec::new(),
            staged_names: HashMap::new(),
            claims: HashMap::new(),
            answered: 0,
            last_answered_at: 0.0,
            forgotten: false,
            engine_profile: spec.engine_profile,
            profile_dir: spec.profile_dir,
            before: spec.before,
            deadline: now + staged.ttl,
            open: true,
            ended_at: None,
            answered_seen: 0,
            failure_seen: false,
            downloads: Vec::new(),
            consent: spec.consent,
            cleared: false,
            untracked: false,
        };
        out.value = Ok(arm.view());
        book.arms.push(arm);
        out
    }

    pub fn drop_new(&self, id: &str, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        if let Some(arm) = book.tracked(id) {
            arm.stop_tracking(now);
            arm.cleared = true;
        }
        let ids = [id.to_owned()];
        book.disarm(
            Some(&ids),
            true,
            now,
            &mut out.purge,
            &mut out.empty_staging,
        );
        book.account(now, &mut out.counts);
        out
    }

    pub fn list(&self, only: Option<&[String]>, now: f64) -> Outcome<Vec<Value>> {
        let mut out = Outcome::of(Vec::new());
        let mut book = self.book.lock();
        book.sweep(now, &mut out.purge);
        book.account(now, &mut out.counts);
        out.value = book
            .arms
            .iter()
            .filter(|a| !a.forgotten)
            .filter(|a| only.is_none_or(|ids| ids.contains(&a.id)))
            .map(Arm::view)
            .collect();
        out
    }

    pub fn disarm(&self, only: Option<&[String]>, now: f64) -> Outcome<u64> {
        let mut out = Outcome::of(0);
        let mut book = self.book.lock();
        for arm in &mut book.arms {
            if only.is_none_or(|ids| ids.contains(&arm.id)) {
                arm.stop_tracking(now);
            }
        }
        out.value = book.disarm(only, false, now, &mut out.purge, &mut out.empty_staging);
        book.account(now, &mut out.counts);
        out
    }

    pub fn clear(&self, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        book.disarm(None, true, now, &mut out.purge, &mut out.empty_staging);
        for arm in &mut book.arms {
            arm.stop_tracking(now);
            arm.cleared = true;
            if arm.kind == Kind::Upload {
                arm.untracked = true;
            }
        }
        out
    }

    pub fn end_for_closed_tabs(&self, state: &BrowserState, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        let mut gone = Vec::new();
        for arm in book.arms.iter_mut().filter(|a| !a.cleared && !a.untracked) {
            if arm
                .tab
                .as_deref()
                .is_some_and(|tab| state.tab(tab).is_none())
            {
                arm.stop_tracking(now);
                arm.cleared = true;
                gone.push(arm.id.clone());
            }
        }
        if !gone.is_empty() {
            book.disarm(
                Some(&gone),
                true,
                now,
                &mut out.purge,
                &mut out.empty_staging,
            );
            book.account(now, &mut out.counts);
        }
        out
    }

    pub fn watches_tabs(&self) -> bool {
        self.book
            .lock()
            .arms
            .iter()
            .any(|a| a.tab.is_some() && !a.cleared && !a.untracked)
    }

    pub fn answer_panel(
        &self,
        ask: &PanelAsk,
        place: &PanelPlace<'_>,
        now: f64,
    ) -> Outcome<Option<Option<Vec<String>>>> {
        let mut out = Outcome::of(None);
        if !ask.save {
            return out;
        }
        let state = place.state;
        let Some(window) = state.window(place.window).filter(|_| {
            crate::control_methods::eligible_kind(state, place.window) == Some("normal")
        }) else {
            return out;
        };
        let profile = state.engine_profile(&window.profile_id);
        let mut book = self.book.lock();
        book.sweep(now, &mut out.purge);
        if !(book.awaiting(now, &profile) && !ask.message && !ask.accessory) {
            return out;
        }
        let mut ranked: Vec<(String, u8, f64)> = Vec::new();
        for arm in book
            .arms
            .iter()
            .filter(|a| !a.forgotten && a.active() && a.kind == Kind::Download)
        {
            let mut rank = 1;
            if let Some(tab) = &arm.tab {
                if place.tab.is_some_and(|asking| asking != tab.as_str()) {
                    continue;
                }
                let Some(tab) = state.tab(tab).filter(|t| !t.is_incognito()) else {
                    continue;
                };
                if tab.profile_id != window.profile_id || tab.window_id.as_str() != place.window {
                    continue;
                }
                rank = 2;
            }
            ranked.push((arm.id.clone(), rank, arm.armed_at));
        }
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
        let taken = ranked
            .iter()
            .position(|(_, _, armed_at)| book.take_target(now, &profile, armed_at * 1000.0));
        let Some(taken) = taken else {
            book.account(now, &mut out.counts);
            return out;
        };
        let pick = ranked[taken].0.clone();
        let picks = Self::download_picks(&mut book, &pick, ask, place.fallback_root, now);
        book.account(now, &mut out.counts);
        out.value = Some(picks);
        out
    }

    pub fn answer_chooser(
        &self,
        state: &BrowserState,
        chooser: &Chooser<'_>,
        now: f64,
    ) -> Outcome<Option<Option<Vec<String>>>> {
        let mut out = Outcome::of(None);
        let Some(tab) = state.tab(chooser.tab).filter(|t| !t.is_incognito()) else {
            return out;
        };
        if crate::control_methods::eligible_kind(state, tab.window_id.as_str()) != Some("normal") {
            return out;
        }
        let mut book = self.book.lock();
        book.sweep(now, &mut out.purge);
        let found = book
            .arms
            .iter()
            .filter(|a| !a.forgotten && a.active() && a.kind == Kind::Upload)
            .filter(|a| a.tab.as_deref() == Some(chooser.tab))
            .max_by(|a, b| a.armed_at.total_cmp(&b.armed_at))
            .map(|a| {
                (
                    a.id.clone(),
                    match_chooser(a, tab, chooser),
                    a.consent.clone(),
                )
            });
        let Some((id, matched, consent)) = found else {
            book.account(now, &mut out.counts);
            return out;
        };
        let ask = PanelAsk {
            save: false,
            multiple: chooser.multiple,
            files: chooser.files,
            message: false,
            accessory: false,
            name: String::new(),
        };
        match matched {
            ChooserMatch::Answer => {
                out.value = Some(Self::upload_picks(
                    &mut book,
                    &id,
                    &ask,
                    now,
                    &mut out.purge,
                ));
            }
            ChooserMatch::OtherFrame => {
                out.counts
                    .push(("cli_files_upload_chooser_refused", 1, consent));
            }
            ChooserMatch::Navigated | ChooserMatch::Moved => {
                let reason = if matched == ChooserMatch::Moved {
                    "tabMoved"
                } else {
                    "navigated"
                };
                if let Some(arm) = book.named(&id) {
                    arm.end("cleared", Some(reason), now, &mut out.purge);
                }
                out.counts
                    .push(("cli_files_upload_chooser_refused", 1, consent));
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn end_for_new_documents(
        &self,
        documents: &dyn Fn(&str) -> Option<(u64, i32)>,
        now: f64,
    ) -> Outcome<()> {
        let mut out = Outcome::of(());
        let watched: Vec<(String, String, u64, i32)> = {
            let book = self.book.lock();
            book.arms
                .iter()
                .filter(|a| !a.forgotten && a.active() && a.kind == Kind::Upload)
                .filter_map(|a| {
                    let doc = a.document.as_ref()?;
                    Some((a.id.clone(), a.tab.clone()?, doc.engine_tab, doc.count))
                })
                .collect()
        };
        let gone: Vec<String> = watched
            .into_iter()
            .filter(|(_, tab, engine_tab, count)| documents(tab) != Some((*engine_tab, *count)))
            .map(|(id, _, _, _)| id)
            .collect();
        if gone.is_empty() {
            return out;
        }
        let mut book = self.book.lock();
        for id in &gone {
            if let Some(arm) = book.named(id).filter(|a| a.active()) {
                arm.end("cleared", Some("navigated"), now, &mut out.purge);
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn end_for_unbound_tab(&self, tab: &str, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        for arm in &mut book.arms {
            if !arm.forgotten
                && arm.active()
                && arm.kind == Kind::Upload
                && arm.tab.as_deref() == Some(tab)
            {
                arm.end("cleared", Some("navigated"), now, &mut out.purge);
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn end_for_moved_tabs(&self, state: &BrowserState, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        for arm in &mut book.arms {
            if !arm.forgotten
                && arm.active()
                && arm.kind == Kind::Upload
                && let Some(tab_id) = arm.tab.as_deref()
                && let Some(tab) = state.tab(tab_id)
                && arm.window.as_deref() != Some(tab.window_id.as_str())
            {
                arm.end("cleared", Some("tabMoved"), now, &mut out.purge);
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn end_for_moved_tab(&self, tab: &str, window: &str, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        for arm in &mut book.arms {
            if !arm.forgotten
                && arm.active()
                && arm.kind == Kind::Upload
                && arm.tab.as_deref() == Some(tab)
                && arm.window.as_deref() != Some(window)
            {
                arm.end("cleared", Some("tabMoved"), now, &mut out.purge);
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn watches_documents(&self) -> bool {
        self.book
            .lock()
            .arms
            .iter()
            .any(|a| !a.forgotten && a.active() && a.kind == Kind::Upload && a.document.is_some())
    }

    fn upload_picks(
        book: &mut Book,
        id: &str,
        ask: &PanelAsk,
        now: f64,
        purge: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        let arm = book.named(id).filter(|a| a.active())?;
        if arm.staged.len() > 1 && !ask.multiple {
            arm.end("failed", Some("oneFileOnly"), now, purge);
            return None;
        }
        if !ask.files {
            arm.end("failed", Some("wantsFolder"), now, purge);
            return None;
        }
        let picked = arm.staged.clone();
        arm.landed = arm.paths.clone();
        arm.answered += 1;
        arm.last_answered_at = now;
        if arm.once {
            arm.state = "answered";
            arm.expires_at = now;
        }
        if let Some(folder) = arm.upload_folder.clone() {
            book.copy_deadlines.insert(folder, now + UPLOAD_RETENTION);
        }
        Some(picked)
    }

    fn download_picks(
        book: &mut Book,
        id: &str,
        ask: &PanelAsk,
        fallback_root: Option<&str>,
        now: f64,
    ) -> Option<Vec<String>> {
        let arm = book.named(id).filter(|a| a.active())?;
        let first = arm.paths.first().cloned().unwrap_or_default();
        let (folder, name) = if arm.folder {
            (first, None)
        } else {
            (parent_of(&first), Some(last_of(&first)))
        };
        arm.answered += 1;
        arm.last_answered_at = now;
        if arm.once {
            arm.state = "answered";
            arm.expires_at = now;
        }
        let wanted = name.unwrap_or_else(|| paths::safe_name(&ask.name));
        let fallback = fallback_root.filter(|root| paths::private_folder(root));
        match paths::plan_staging(&folder, &arm.id, &wanted, fallback) {
            Ok((staging, staged_name)) => {
                arm.staging_folders.push(staging.clone());
                arm.staged_names.insert(staging.clone(), wanted);
                Some(vec![join(&staging, &staged_name)])
            }
            Err(reason) => {
                arm.state = "failed";
                arm.reason = Some(reason.into());
                None
            }
        }
    }

    pub fn note_prompt(&self, d: &Download, now: f64) {
        let id = d.id.as_str();
        if id.is_empty() {
            return;
        }
        let waiting = d.off_the_record != Some(true)
            && d.state == DownloadState::Downloading
            && d.path.is_empty();
        let mut book = self.book.lock();
        book.drop_stale(now);
        if !waiting {
            book.awaiting.remove(id);
            return;
        }
        if !book.awaiting.contains_key(id) && book.awaiting.len() < MAX_AWAITING {
            book.awaiting.insert(
                id.to_owned(),
                Awaiting {
                    since: now,
                    profile: d.profile.clone().unwrap_or_default(),
                    taken: false,
                    start_time: d.start_time.map_or(-1.0, f64::floor),
                },
            );
        }
    }

    fn claim_native(book: &mut Book, arm_id: &str, download: &str, path: &str, now: f64) -> bool {
        if download.is_empty() || path.is_empty() {
            return false;
        }
        let Some(index) = book
            .arms
            .iter()
            .position(|a| a.id == arm_id && !a.forgotten && a.kind == Kind::Download)
        else {
            return false;
        };
        if book.arms[index].claims.contains_key(download) {
            return true;
        }
        for (i, other) in book.arms.iter().enumerate() {
            if other.forgotten || other.kind != Kind::Download {
                continue;
            }
            if other.claims.contains_key(download) && i != index {
                return false;
            }
            if !other.in_staging(path) {
                continue;
            }
            if i != index {
                return false;
            }
            book.arms[index]
                .claims
                .insert(download.to_owned(), path.to_owned());
            return true;
        }
        let arm = &mut book.arms[index];
        if !arm.active() {
            return false;
        }
        arm.claims.insert(download.to_owned(), path.to_owned());
        arm.answered += 1;
        arm.last_answered_at = now;
        if arm.once {
            arm.state = "claimed";
            arm.expires_at = now;
        }
        true
    }

    fn release_native(book: &mut Book, arm_id: &str, download: &str, state: &str) -> Vec<String> {
        let Some(arm) = book.named(arm_id) else {
            return Vec::new();
        };
        let Some(claimed) = arm.claims.remove(download) else {
            return Vec::new();
        };
        let mut empty = Vec::new();
        if arm.in_staging(&claimed) {
            let folder = parent_of(&claimed);
            arm.staging_folders.retain(|f| f != &folder);
            arm.staged_names.remove(&folder);
            empty.push(folder);
        }
        if !arm.active() && arm.landed.is_empty() {
            arm.state = "failed";
            arm.reason = Some(if state == "cancelled" {
                "cancelled".into()
            } else {
                "downloadFailed".into()
            });
        }
        empty
    }

    pub fn note_download(&self, d: &Download, now: f64) -> Outcome<(bool, Option<Settle>)> {
        let mut out = Outcome::of((false, None));
        if d.off_the_record == Some(true) {
            return out;
        }
        let id = d.id.as_str().to_owned();
        let mut book = self.book.lock();
        let state = d.state.key();
        let arm_id = match book.by_download.get(&id).cloned() {
            Some(arm) => arm,
            None => {
                let ended = matches!(d.state, DownloadState::Failed | DownloadState::Cancelled);
                if d.path.is_empty() {
                    return out;
                }
                if ended && !STAGING_MARKS.iter().any(|mark| d.path.contains(mark)) {
                    return out;
                }
                let profile = d.profile.clone().unwrap_or_default();
                let mut candidates: Vec<(String, bool, f64)> = book
                    .arms
                    .iter()
                    .filter(|a| a.kind == Kind::Download && !a.cleared && !a.untracked)
                    .filter(|a| now < a.deadline + STAGED_HANDOFF && !a.before.contains(&id))
                    .filter(|a| {
                        d.start_time
                            .is_none_or(|start| start.floor() >= (a.armed_at * 1000.0).floor())
                    })
                    .filter(|a| {
                        a.engine_profile.as_ref().is_none_or(|p| *p == profile)
                            || a.profile_dir.as_deref() == Some(profile.as_str())
                    })
                    .filter(|a| !a.once || a.downloads.is_empty())
                    .map(|a| (a.id.clone(), a.tab.is_some(), a.deadline))
                    .collect();
                candidates.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
                let claimed = candidates
                    .into_iter()
                    .find(|(arm, _, _)| Self::claim_native(&mut book, arm, &id, &d.path, now));
                let Some((arm_id, _, _)) = claimed else {
                    return out;
                };
                book.by_download.insert(id.clone(), arm_id.clone());
                if let Some(arm) = book.tracked(&arm_id) {
                    arm.downloads.push(Progress {
                        download_id: id.clone(),
                        state: "downloading",
                        path: None,
                        bytes: 0.0,
                        reason: None,
                        source_left: false,
                        source_left_at: None,
                    });
                    if arm.once {
                        arm.stop_tracking(now);
                    }
                }
                arm_id
            }
        };
        out.value.0 = true;
        let settling = book.settling.contains(&id);
        let Some(arm) = book.tracked(&arm_id) else {
            return out;
        };
        let consent = arm.consent.clone();
        let Some(row) = arm
            .downloads
            .iter_mut()
            .find(|r| r.download_id == id && r.state == "downloading")
        else {
            book.account(now, &mut out.counts);
            return out;
        };
        let bytes = if d.received != 0.0 {
            d.received
        } else if d.total != 0.0 {
            d.total
        } else {
            row.bytes
        };
        row.bytes = bytes;
        if !d.path.is_empty() {
            row.path = Some(d.path.clone());
        }
        match d.state {
            DownloadState::Downloading => {}
            DownloadState::Finished => {
                if d.dangerous != Some(true) && !settling {
                    book.settling.insert(id.clone());
                    out.value.1 = Some(Settle {
                        arm: arm_id,
                        download: id,
                        path: d.path.clone(),
                    });
                }
            }
            DownloadState::Failed | DownloadState::Cancelled => {
                row.state = state;
                out.counts.push(("cli_files_arm_failures", 1, consent));
                out.empty_staging = Self::release_native(&mut book, &arm_id, &id, state);
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn place(&self, settle: &Settle) -> Placed {
        let found = {
            let mut book = self.book.lock();
            book.named(&settle.arm)
                .filter(|a| a.kind == Kind::Download)
                .map(|arm| {
                    let claimed = arm.claims.get(&settle.download).cloned();
                    let prompted = claimed.is_some() && arm.in_staging(&settle.path);
                    let staged_name = prompted
                        .then(|| arm.staged_names.get(&parent_of(&settle.path)).cloned())
                        .flatten();
                    (
                        claimed,
                        arm.paths.first().cloned().unwrap_or_default(),
                        arm.folder,
                        prompted,
                        staged_name,
                    )
                })
        };
        let Some((Some(claimed), destination, folder, prompted, staged_name)) = found else {
            return Self::refused_place("notClaimed");
        };
        if claimed != settle.path && !prompted && parent_of(&claimed) != parent_of(&settle.path) {
            return Self::refused_place("notClaimed");
        }
        let mut placed = Placed::default();
        for _ in 0..PLACE_TRIES {
            let target = if folder {
                match paths::free_path_in(
                    &destination,
                    staged_name.as_deref().unwrap_or(&last_of(&settle.path)),
                ) {
                    Ok(target) => target,
                    Err(reason) => {
                        placed = Self::refused_place(reason);
                        break;
                    }
                }
            } else {
                destination.clone()
            };
            placed = paths::place_file(&settle.path, &target);
            if placed.ok
                || placed.recovery_path.is_some()
                || !folder
                || placed.reason.as_deref() != Some("exists")
            {
                break;
            }
        }
        let mut book = self.book.lock();
        let staging = parent_of(&settle.path);
        if let Some(arm) = book.named(&settle.arm) {
            if placed.ok {
                arm.landed.push(placed.path.clone());
            } else {
                arm.state = "failed";
                arm.reason = placed.reason.clone();
            }
            arm.claims.remove(&settle.download);
            if placed.ok && prompted {
                arm.staging_folders.retain(|f| f != &staging);
                arm.staged_names.remove(&staging);
            }
        }
        drop(book);
        if placed.ok && prompted {
            paths::remove_empty_dir(&staging);
        }
        if !placed.ok && placed.recovery_path.is_none() && prompted {
            placed.recovery_path = Some(settle.path.clone());
        }
        placed
    }

    fn refused_place(reason: &str) -> Placed {
        Placed {
            reason: Some(reason.into()),
            ..Placed::default()
        }
    }

    pub fn settled(&self, settle: &Settle, placed: &Placed, now: f64) -> Outcome<Option<String>> {
        let mut out = Outcome::of(None);
        let mut book = self.book.lock();
        book.settling.remove(&settle.download);
        if let Some(arm) = book.tracked(&settle.arm) {
            let consent = arm.consent.clone();
            if let Some(row) = arm
                .downloads
                .iter_mut()
                .find(|r| r.download_id == settle.download)
            {
                if placed.ok {
                    row.state = "finished";
                    row.path = Some(placed.path.clone());
                    row.bytes = placed.bytes as f64;
                    row.source_left = placed.source_left;
                    row.source_left_at =
                        placed.recovery_path.clone().filter(|_| placed.source_left);
                    out.counts.push(("cli_files_downloads_placed", 1, consent));
                    if placed.path != settle.path {
                        out.value = Some(placed.path.clone());
                    }
                } else {
                    row.state = "failed";
                    row.reason = placed.reason.clone();
                    if let Some(staged) = &placed.recovery_path {
                        row.path = Some(staged.clone());
                    }
                    out.counts.push(("cli_files_arm_failures", 1, consent));
                }
            }
        }
        book.account(now, &mut out.counts);
        out
    }

    pub fn next_copy_deadline(&self) -> Option<f64> {
        self.book
            .lock()
            .copy_deadlines
            .values()
            .copied()
            .min_by(f64::total_cmp)
    }

    pub fn sweep(&self, now: f64) -> Outcome<()> {
        let mut out = Outcome::of(());
        let mut book = self.book.lock();
        book.sweep(now, &mut out.purge);
        book.account(now, &mut out.counts);
        out
    }
}
