use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{ArmedPanel, EngineTabId, EngineWindowId, FileChooserAsk, FilePanelAsk};
use ardia_state::downloads::Download;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Value, json};

use super::kit::{STOPPED, bad, failed, no_window, now, or_done, refused, tab_of};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::file_arms::paths::{clipped, path_problem};
use crate::file_arms::{
    Chooser, Count, DEFAULT_ARM_SECONDS, Document, Kind, MAX_ARMS, PanelAsk, PanelPlace, Refusal,
    Settle, Spec, UNSUPPORTED, now_seconds, stage, supported,
};
use crate::ipc::ControlError;

const UPLOAD_ROOT: &str = "file-arms";
const DOWNLOAD_STAGING_ROOT: &str = "download-staging";

fn record(counts: Vec<Count>) {
    for (field, by, consent) in counts {
        ardia_telemetry::counts::add_for(consent.as_ref(), field, by);
    }
}

fn reason_text(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "notAbsolute" => "isn't an absolute path",
        "badCharacters" => "holds a NUL or a line break",
        "tooLong" => "is too long",
        "traversal" => "steps through . or ..",
        "missing" => "doesn't exist",
        "unreadable" => "can't be read",
        "notAFile" => "isn't a regular file",
        "folderUpload" => "is a folder; only files can be armed for upload",
        "stagingFailed" => "couldn't be copied for the page to read",
        "symlink" => "is a symbolic link; name the file itself",
        "exists" => "already exists; Ardia won't replace a file",
        "folderMissing" => "is in a folder that doesn't exist",
        "notAFolder" => "is inside something that isn't a folder",
        "folderNotWritable" => "is in a folder Ardia can't write to",
        "badName" => "has a name a file can't take",
        _ => return None,
    })
}

fn refusal(r: &Refusal) -> ControlError {
    match r.reason.as_str() {
        "noTab" => no_window("That tab has no page loaded; wake it first."),
        "tooMany" => refused(format!(
            "At most {MAX_ARMS} file arms wait at once; clear some with files.disarm."
        )),
        "onceForFile" => bad(
            "A download path names one file; arm again for the next one, or name a folder to keep answering.",
        ),
        "unsupported" => refused(UNSUPPORTED),
        "stopped" => failed(STOPPED),
        "tabBusy" => refused(format!(
            "Upload arm {} already waits in this tab; clear it with files.disarm first.",
            r.arm.as_deref().unwrap_or("another arm")
        )),
        other => match reason_text(other) {
            Some(why) => {
                let path = r
                    .path
                    .as_deref()
                    .map_or_else(|| "The path".to_owned(), |p| clipped(p, 200));
                bad(format!("{path} {why}."))
            }
            None => failed(format!("Ardia couldn't arm that ({}).", clipped(other, 40))),
        },
    }
}

fn arm_id() -> Option<String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .ok()?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Some(format!("f-{hex}"))
}

fn id_list(p: &Value) -> Option<Vec<String>> {
    p.get("arms").and_then(Value::as_array).map(|arms| {
        arms.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn arm_upload(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let tab = or_done!(tab_of(&now(c), p.get("tab")), done);
    let paths = p
        .get("paths")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    arm(c, Kind::Upload, Some(tab), paths, &p, done);
}

fn arm_download(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let tab = match p.get("tab") {
        Some(tab) => match tab_of(&now(c), Some(tab)) {
            Ok(tab) => Some(tab),
            Err(e) => return done(Err(e)),
        },
        None => None,
    };
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    arm(c, Kind::Download, tab, vec![path], &p, done);
}

fn arm(
    c: &AppCoordinator,
    kind: Kind,
    tab: Option<Arc<Tab>>,
    paths: Vec<String>,
    p: &Value,
    done: Done,
) {
    let consent = crate::counted::token();
    if !supported() {
        return done(Err(refused(UNSUPPORTED)));
    }
    if let Some(problem) = paths.iter().find_map(|path| path_problem(path)) {
        return done(Err(bad(format!("{problem}."))));
    }
    let Some(id) = arm_id() else {
        return done(Err(failed("Ardia couldn't arm that (random).")));
    };
    let s = now(c);
    let document = match (kind, &tab) {
        (Kind::Upload, Some(tab)) => c.tab_document(&tab.id),
        _ => None,
    };
    let spec = Spec {
        id,
        kind,
        tab: tab.as_ref().map(|t| t.id.as_str().to_owned()),
        window: tab.as_ref().map(|t| t.window_id.as_str().to_owned()),
        document,
        paths,
        once: p.get("once").and_then(Value::as_bool).unwrap_or(true),
        seconds: p
            .get("seconds")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_ARM_SECONDS),
        engine_profile: tab.as_ref().map(|t| s.engine_profile(&t.profile_id)),
        profile_dir: tab
            .as_ref()
            .and_then(|t| c.service_profile_dir(&t.profile_id)),
        before: s
            .downloads
            .items()
            .iter()
            .map(|d| d.id.as_str().to_owned())
            .collect(),
        consent: consent.clone(),
    };
    let arms = c.file_arms.clone();
    let generation = arms.generation();
    let root = c
        .config
        .data_dir
        .as_ref()
        .map(|dir| dir.join(UPLOAD_ROOT).to_string_lossy().into_owned());
    if kind == Kind::Upload
        && let Some(root) = &root
    {
        arms.sweep_root_once(root);
    }
    let coordinator = c.weak();
    let id = spec.id.clone();
    let tab_id = spec.tab.clone();
    let expected_window = spec.window.clone();
    let expected_document = spec.document.clone();
    let reply = Arc::new(parking_lot::Mutex::new(Some(done)));
    let answer = reply.clone();
    let started = crate::counted::thread_under("ardia-file-arm", consent.clone(), move || {
        let staged = stage(spec, root.as_deref());
        let Some(coordinator) = coordinator.upgrade() else {
            return;
        };
        coordinator.post_under(consent.clone(), move |c| {
            let Some(done) = answer.lock().take() else {
                return;
            };
            let staged = match staged {
                Ok(staged) => staged,
                Err(r) => return done(Err(refusal(&r))),
            };
            let (registered, counts) = arms.register(staged, generation, now_seconds()).finish();
            record(counts);
            let view = match registered {
                Ok(view) => view,
                Err(r) => return done(Err(refusal(&r))),
            };
            if let Some(tab) = &tab_id {
                let live = now(c);
                let Some(live_tab) = live.tab(tab) else {
                    record(arms.drop_new(&id, now_seconds()).finish().1);
                    return done(Err(no_window("The tab closed while Ardia armed it, so nothing is armed.")));
                };
                if expected_window.as_deref() != Some(live_tab.window_id.as_str()) {
                    record(arms.drop_new(&id, now_seconds()).finish().1);
                    return done(Err(refused("The tab moved to another window while Ardia armed it, so nothing is armed.")));
                }
                if kind == Kind::Upload && c.tab_document(&TabId::new(tab)) != expected_document {
                    record(arms.drop_new(&id, now_seconds()).finish().1);
                    return done(Err(refused("The tab navigated while Ardia armed it, so nothing is armed.")));
                }
            }
            let field = match kind {
                Kind::Upload => "cli_files_upload_arms",
                Kind::Download => "cli_files_download_arms",
            };
            ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
            done(Ok(view));
        });
    });
    if let Err(problem) = started {
        log::warn!("[automation] a file arm didn't start: {problem}");
        if let Some(done) = reply.lock().take() {
            done(Err(failed("Ardia couldn't arm that (no thread).")));
        }
    }
}

fn arms(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    if !supported() {
        return Ok(json!({ "items": [] }));
    }
    let only = id_list(p);
    let (items, counts) = c.file_arms.list(only.as_deref(), now_seconds()).finish();
    record(counts);
    Ok(json!({ "items": items }))
}

fn disarm(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    if !supported() {
        return Ok(json!({ "cleared": 0 }));
    }
    let only = id_list(p);
    let (cleared, counts) = c.file_arms.disarm(only.as_deref(), now_seconds()).finish();
    record(counts);
    Ok(json!({ "cleared": cleared }))
}

impl AppCoordinator {
    pub(crate) fn clear_file_arms(&self) {
        record(self.file_arms.clear(now_seconds()).finish().1);
    }

    pub(crate) fn note_tabs_for_file_arms(&self, state: &BrowserState) {
        if self.file_arms.watches_tabs() {
            record(
                self.file_arms
                    .end_for_closed_tabs(state, now_seconds())
                    .finish()
                    .1,
            );
            record(
                self.file_arms
                    .end_for_moved_tabs(state, now_seconds())
                    .finish()
                    .1,
            );
        }
        if self.file_arms.watches_documents() {
            self.post(|c| c.end_upload_arms_for_new_documents());
        }
    }

    pub(crate) fn note_document_committed_for_file_arms(&self) {
        if self.file_arms.watches_documents() {
            self.end_upload_arms_for_new_documents();
        }
    }

    pub(crate) fn end_upload_arms_for_unbound_tab(&self, tab: &TabId) {
        if self.file_arms.watches_documents() {
            record(
                self.file_arms
                    .end_for_unbound_tab(tab.as_str(), now_seconds())
                    .finish()
                    .1,
            );
        }
    }

    pub(crate) fn end_upload_arms_for_moved_tab(&self, tab: &TabId, window: &WindowId) {
        if self.file_arms.watches_tabs() {
            record(
                self.file_arms
                    .end_for_moved_tab(tab.as_str(), window.as_str(), now_seconds())
                    .finish()
                    .1,
            );
        }
    }

    fn tab_document(&self, tab: &TabId) -> Option<Document> {
        if self.is_webkit_page(tab) {
            let (count, origin) = crate::webkit::page::committed_document(tab)?;
            return Some(Document {
                engine_tab: 0,
                count,
                origin,
            });
        }
        let engine_tab = self.engine_tab(tab)?;
        let info = self.engine()?.tab_info(engine_tab).ok()?;
        Some(Document {
            engine_tab: engine_tab.get(),
            count: info.committed_document_count,
            origin: info.document_origin.filter(|o| !o.is_empty())?,
        })
    }

    fn tab_document_version(&self, tab: &TabId) -> Option<(u64, i32)> {
        if self.is_webkit_page(tab) {
            let count = crate::webkit::page::document_count(tab);
            return (count != 0).then_some((0, count));
        }
        let engine_tab = self.engine_tab(tab)?;
        let info = self.engine()?.tab_info(engine_tab).ok()?;
        Some((engine_tab.get(), info.committed_document_count))
    }

    fn end_upload_arms_for_new_documents(&self) {
        let documents = |tab: &str| self.tab_document_version(&TabId::new(tab));
        record(
            self.file_arms
                .end_for_new_documents(&documents, now_seconds())
                .finish()
                .1,
        );
    }

    pub(crate) fn answer_armed_chooser(
        &self,
        tab: EngineTabId,
        ask: &FileChooserAsk,
    ) -> ArmedPanel {
        let Some(state_tab) = self.state_tab(tab) else {
            return ArmedPanel::NotArmed;
        };
        let state_window = ask.window.and_then(|w| self.state_window(w));
        let state = self.store().snapshot();
        let chooser = Chooser {
            tab: state_tab.as_str(),
            engine_tab: tab.get(),
            window: state_window.as_ref().map(|w| w.as_str()),
            multiple: ask.multiple,
            files: ask.files,
            origin: &ask.origin,
            documents: ask.documents,
        };
        let (answer, counts) = self
            .file_arms
            .answer_chooser(&state, &chooser, now_seconds())
            .finish();
        record(counts);
        self.sweep_file_arm_copies_later();
        match answer {
            None => ArmedPanel::NotArmed,
            Some(None) => ArmedPanel::Cancel,
            Some(Some(paths)) => ArmedPanel::Chose(paths),
        }
    }

    pub(crate) fn answer_armed_panel(
        &self,
        window: EngineWindowId,
        ask: &FilePanelAsk,
    ) -> ArmedPanel {
        let Some(state_window) = self.bridge.lock().windows.by_right(&window).cloned() else {
            return ArmedPanel::NotArmed;
        };
        let state = self.store().snapshot();
        self.answer_armed_panel_in(&state, state_window.as_str(), None, ask)
    }

    pub fn answer_armed_webkit_panel(
        &self,
        tab: &ardia_state::TabId,
        ask: &crate::webkit::file_panel::UploadAsk,
    ) -> ArmedPanel {
        if ask.directories {
            return ArmedPanel::NotArmed;
        }
        let state = self.store().snapshot();
        if !crate::control_methods::eligible_tab(&state, tab.as_str()) {
            return ArmedPanel::NotArmed;
        }
        let Some(window) = state.tab(tab.as_str()).map(|t| t.window_id.clone()) else {
            return ArmedPanel::NotArmed;
        };
        let Some((engine_tab, documents)) = (match ask.documents {
            Some(0) => None,
            Some(count) => Some((0, count)),
            None => self.tab_document_version(tab),
        }) else {
            return ArmedPanel::NotArmed;
        };
        let chooser = Chooser {
            tab: tab.as_str(),
            engine_tab,
            window: Some(window.as_str()),
            multiple: ask.multiple,
            files: true,
            origin: ask.origin.as_str(),
            documents,
        };
        let (answer, counts) = self
            .file_arms
            .answer_chooser(&state, &chooser, now_seconds())
            .finish();
        record(counts);
        self.sweep_file_arm_copies_later();
        match answer {
            None => ArmedPanel::NotArmed,
            Some(None) => ArmedPanel::Cancel,
            Some(Some(paths)) => ArmedPanel::Chose(paths),
        }
    }

    fn answer_armed_panel_in(
        &self,
        state: &BrowserState,
        state_window: &str,
        tab: Option<&str>,
        ask: &FilePanelAsk,
    ) -> ArmedPanel {
        let fallback = self.config.data_dir.as_ref().map(|dir| {
            dir.join(DOWNLOAD_STAGING_ROOT)
                .to_string_lossy()
                .into_owned()
        });
        let ask = PanelAsk {
            save: ask.save,
            multiple: ask.multiple,
            files: ask.files,
            message: ask.message,
            accessory: ask.accessory,
            name: ask.name.clone(),
        };
        let place = PanelPlace {
            state,
            window: state_window,
            tab,
            fallback_root: fallback.as_deref(),
        };
        let (answer, counts) = self
            .file_arms
            .answer_panel(&ask, &place, now_seconds())
            .finish();
        record(counts);
        self.sweep_file_arm_copies_later();
        match answer {
            None => ArmedPanel::NotArmed,
            Some(None) => ArmedPanel::Cancel,
            Some(Some(paths)) => ArmedPanel::Chose(paths),
        }
    }

    fn sweep_file_arm_copies_later(&self) {
        let Some(deadline) = self.file_arms.next_copy_deadline() else {
            return;
        };
        let wait = Duration::from_secs_f64((deadline - now_seconds()).max(0.0) + 0.05);
        self.later_under("ardia-file-arm-copies", None, wait, |c| {
            record(c.file_arms.sweep(now_seconds()).finish().1);
        });
    }

    pub(crate) fn note_download_for_arms(&self, download: &Download) -> bool {
        let at = now_seconds();
        self.file_arms.note_prompt(download, at);
        let ((claimed, settle), counts) = self.file_arms.note_download(download, at).finish();
        record(counts);
        if claimed {
            crate::download_hooks::claim_download(download.id.as_str());
        }
        if let Some(settle) = settle {
            self.place_armed_download(settle);
        }
        claimed
    }

    fn place_armed_download(&self, settle: Settle) {
        let arms = self.file_arms.clone();
        let coordinator = self.weak();
        let started = crate::counted::thread_under("ardia-file-arm-place", None, move || {
            let placed = arms.place(&settle);
            if placed.ok {
                crate::download_hooks::remember_download_move(
                    &settle.download,
                    &settle.path,
                    &placed.path,
                );
            }
            let Some(coordinator) = coordinator.upgrade() else {
                return;
            };
            coordinator.post_under(None, move |c| {
                let (moved_to, counts) = arms.settled(&settle, &placed, now_seconds()).finish();
                record(counts);
                if let Some(landed) = moved_to {
                    c.point_download_row_at(
                        &ardia_state::DownloadId::new(settle.download.as_str()),
                        &landed,
                    );
                }
            });
        });
        if let Err(problem) = started {
            log::warn!("[automation] an armed download wasn't placed: {problem}");
        }
    }
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "files.armUpload", true, Later(arm_upload), "{arm, kind, tab, paths | path, folder?, once, state, reason?, armedAt, expiresAt, answered, chosen?, downloads?}",
        "Answer the next file chooser opened by this tab's current document (or a same-origin frame in it) with these files, without showing a panel or taking focus; one waiting upload arm per tab",
        schema::obj(json!({
            "tab": schema::tab(),
            "paths": {
                "type": "array",
                "items": schema::text("An absolute path on this Mac, at most 1024 bytes"),
                "minItems": 1,
                "maxItems": 64,
                "description": "Regular files to choose (Ardia hands the page its own copy of each); more than one only for a chooser that takes several"
            },
            "once": schema::bool("Answer only the next one (default true); false keeps answering until the time runs out or files.disarm"),
            "seconds": schema::int("How long the arm waits, in seconds (default 120, at most 600)", Some(1), Some(600))
        }), &["tab", "paths"])
    },
    method! {
        "files.armDownload", true, Later(arm_download), "{arm, kind, tab, paths | path, folder?, once, state, reason?, armedAt, expiresAt, answered, chosen?, downloads?}",
        "Save the next download to this path without asking where, and report its id, path, size and state in files.arms",
        schema::obj(json!({
            "tab": schema::text("Only a download started in this tab's profile; the next download in any regular profile when left out"),
            "path": schema::text("A file that doesn't exist yet, in a folder that does; or an existing folder, where each download keeps its own name"),
            "once": schema::bool("Answer only the next one (default true); false keeps answering until the time runs out or files.disarm"),
            "seconds": schema::int("How long the arm waits, in seconds (default 120, at most 600)", Some(1), Some(600))
        }), &["path"])
    },
    method! {
        "files.arms", false, Now(arms), "{items: [{arm, kind, tab, paths | path, folder?, once, state, reason?, armedAt, expiresAt, answered, chosen?, downloads?}]}",
        "Armed uploads and downloads from the last ten minutes and how each went: the files chosen, and each download's id, path, bytes and state",
        schema::obj(
            json!({ "arms": schema::ids("Arm ids from files.armUpload or files.armDownload", 64) }),
            &[],
        )
    },
    method! {
        "files.disarm", true, Now(disarm), "{cleared}",
        "Stop armed uploads and downloads before they answer",
        schema::obj(
            json!({ "arms": schema::ids("These arms; every waiting arm when left out", 64) }),
            &[],
        )
    },
];
