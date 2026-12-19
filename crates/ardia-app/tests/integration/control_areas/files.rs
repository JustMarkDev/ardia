use ardia_engine::{
    ArmedPanel, BrowserEngine, DownloadEvent, DownloadItem, EngineEvent, FileChooserAsk,
    FilePanelAsk,
};

use crate::control_areas::{Rig, err};
use ardia_state::{TabId, WindowId, actions::Action, settings::SettingsPatch};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn files_rig() -> Rig {
    let rig = Rig::new();
    rig.engine
        .set_policy(Arc::new(ardia_app::policy::AppPolicy::new(
            rig.app.weak(),
            Vec::new(),
        )));
    rig
}

fn real_dir() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("dir");
    let real = std::fs::canonicalize(dir.path()).expect("real");
    (dir, real)
}

fn text(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs_f64()
        * 1000.0
}

fn chooser() -> FilePanelAsk {
    FilePanelAsk {
        files: true,
        ..FilePanelAsk::default()
    }
}

impl Rig {
    fn arm_copies(&self, arm: &Value) -> std::path::PathBuf {
        self._dir
            .path()
            .join("file-arms")
            .join(arm["arm"].as_str().expect("arm id"))
    }

    fn chooser_in(&self, tab: &TabId, frame_origin: Option<&str>) -> ArmedPanel {
        let engine_tab = self.app.engine_tab(tab).expect("engine tab");
        let info = self.engine.tab_info(engine_tab).expect("tab info");
        let state = self.app.store().snapshot();
        let engine_window = state
            .tab(tab.as_str())
            .and_then(|t| self.app.engine_window(&t.window_id));
        let origin = frame_origin.map_or_else(
            || info.document_origin.clone().unwrap_or_default(),
            str::to_owned,
        );
        self.engine.simulate_file_chooser(
            engine_tab,
            &FileChooserAsk {
                multiple: false,
                files: true,
                main_frame: frame_origin.is_none(),
                origin,
                documents: info.committed_document_count,
                window: engine_window,
            },
        )
    }

    fn navigate(&self, tab: &TabId, url: &str) {
        self.app
            .dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input: url.into(),
            })
            .expect("navigate");
        for _ in 0..6 {
            self.app.pump();
        }
    }

    fn engine_window(&self, window: &WindowId) -> ardia_engine::EngineWindowId {
        self.app.engine_window(window).expect("engine window")
    }

    fn open_window(&self, kind: ardia_state::windows::WindowKind) -> WindowId {
        let before = self.app.store().snapshot().window_order.clone();
        self.app
            .dispatch_action(Action::OpenWindow {
                kind,
                profile: None,
                url: Some("https://other.example/".into()),
                frame: None,
            })
            .expect("window");
        for _ in 0..4 {
            self.app.pump();
        }
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .find(|w| !before.contains(w))
            .cloned()
            .expect("a new window")
    }

    fn first_tab(&self, window: &WindowId) -> TabId {
        let state = self.app.store().snapshot();
        state.window(window.as_str()).expect("window").tab_ids[0].clone()
    }

    fn download(&self, id: &str, path: &str, state: &str, start: f64) {
        self.engine
            .emit(EngineEvent::Download(DownloadEvent::Changed {
                profile: Some(String::new()),
                item: Box::new(DownloadItem {
                    id: id.into(),
                    url: "https://files.example/a.zip".into(),
                    filename: path.rsplit('/').next().unwrap_or_default().into(),
                    path: path.into(),
                    state: state.into(),
                    received: 5.0,
                    total: 5.0,
                    start_time: start,
                    ..DownloadItem::default()
                }),
            }));
        for _ in 0..4 {
            self.app.pump();
        }
    }

    fn arm_row(&mut self, arm: &Value) -> Value {
        let listed = self.result("files.arms", json!({ "arms": [arm["arm"]] }));
        listed["items"][0].clone()
    }

    fn arm_settles(&mut self, arm: &Value, state: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let row = self.arm_row(arm);
            if row["state"] == state {
                return row;
            }
            assert!(Instant::now() < deadline, "the arm stayed {}", row["state"]);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn download_path(&self, id: &str) -> String {
        let state = self.app.store().snapshot();
        state
            .downloads
            .items()
            .iter()
            .find(|d| d.id.as_str() == id)
            .map(|d| d.path.clone())
            .expect("a download row")
    }
}

#[test]
fn files_arm_upload_answers_only_the_armed_tabs_own_document() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let report = real.join("report.pdf");
    std::fs::write(&report, "pdf").expect("write");
    let tab = rig.open("https://a.example/");
    let sibling = rig.open("https://b.example/");
    let armed = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&report)] }),
    );
    assert_eq!(armed["kind"], "upload");
    assert_eq!(armed["tab"], json!(tab.as_str()));
    assert_eq!(armed["state"], "armed");
    assert_eq!(armed["once"], true);
    assert_eq!(armed["paths"], json!([text(&report)]));
    assert_eq!(armed["chosen"], json!([]));
    assert_eq!(armed["answered"], 0);
    let expires = armed["expiresAt"].as_f64().expect("expires");
    let made = armed["armedAt"].as_f64().expect("armed at");
    assert!((expires - made - 120_000.0).abs() < 1.0);
    assert_eq!(
        rig.chooser_in(&sibling, None),
        ArmedPanel::NotArmed,
        "another tab in the same window gets nothing"
    );
    let window = rig.engine_window(&rig.window());
    assert_eq!(
        rig.engine.simulate_file_panel(window, &chooser()),
        ArmedPanel::NotArmed,
        "a window's open panel names no tab, so it is never answered"
    );
    assert_eq!(
        rig.chooser_in(&tab, Some("https://frame.example")),
        ArmedPanel::NotArmed,
        "a frame of another origin in the armed document gets nothing"
    );
    assert_eq!(
        rig.chooser_in(&tab, Some("")),
        ArmedPanel::NotArmed,
        "an opaque frame gets nothing"
    );
    assert_eq!(rig.arm_row(&armed)["state"], "armed");
    let ArmedPanel::Chose(picked) = rig.chooser_in(&tab, None) else {
        panic!("the armed tab's own document is answered");
    };
    assert_eq!(picked.len(), 1);
    assert_ne!(picked[0], text(&report), "the page gets Ardia's copy");
    assert!(picked[0].starts_with(&text(&rig.arm_copies(&armed))));
    assert!(picked[0].ends_with("/0/report.pdf"));
    assert_eq!(std::fs::read_to_string(&picked[0]).expect("copy"), "pdf");
    assert_eq!(
        rig.chooser_in(&tab, None),
        ArmedPanel::NotArmed,
        "a once arm answers one chooser"
    );
    let row = rig.arm_row(&armed);
    assert_eq!(row["state"], "answered");
    assert_eq!(row["chosen"], json!([text(&report)]));
    assert_eq!(row["answered"], 1);
}

#[test]
fn files_arm_upload_ends_when_its_tab_leaves_the_armed_document() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let report = real.join("report.pdf");
    std::fs::write(&report, "pdf").expect("write");
    let tab = rig.open("https://a.example/");
    let armed = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&report)] }),
    );
    assert!(rig.arm_copies(&armed).exists());
    rig.navigate(&tab, "https://evil.example/");
    assert_eq!(
        rig.chooser_in(&tab, None),
        ArmedPanel::NotArmed,
        "the next document in the tab gets nothing"
    );
    let row = rig.arm_row(&armed);
    assert_eq!(row["state"], "cleared");
    assert_eq!(row["reason"], "navigated");
    assert_eq!(row["answered"], 0);
    assert!(
        !rig.arm_copies(&armed).exists(),
        "an arm that never answered drops its copies"
    );
    let again = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&report)] }),
    );
    rig.navigate(&tab, "https://a.example/");
    assert_eq!(
        rig.chooser_in(&tab, None),
        ArmedPanel::NotArmed,
        "coming back to the first origin is still a new document"
    );
    assert_eq!(rig.arm_row(&again)["reason"], "navigated");
}

#[test]
fn a_webkit_upload_arm_answers_only_its_own_tabs_file_chooser() {
    use ardia_app::webkit::file_panel::UploadAsk;
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let report = real.join("report.pdf");
    std::fs::write(&report, "pdf").expect("write");
    let tab = rig.open("https://a.example/");
    let arm = |rig: &mut Rig| {
        rig.result(
            "files.armUpload",
            json!({ "tab": tab.as_str(), "paths": [text(&report)] }),
        )
    };
    let first = arm(&mut rig);
    let folder = rig.app.answer_armed_webkit_panel(
        &tab,
        &UploadAsk {
            multiple: false,
            directories: true,
            origin: "https://a.example".into(),
            documents: None,
        },
    );
    assert_eq!(
        folder,
        ArmedPanel::NotArmed,
        "a folder chooser is never answered, so the person's own panel shows"
    );
    assert_eq!(
        rig.arm_row(&first)["state"],
        "armed",
        "and the arm waits on"
    );
    let other_origin = rig.app.answer_armed_webkit_panel(
        &tab,
        &UploadAsk {
            multiple: false,
            directories: false,
            origin: "https://evil.example".into(),
            documents: None,
        },
    );
    assert_eq!(
        other_origin,
        ArmedPanel::NotArmed,
        "a cross-origin frame never takes an upload arm"
    );
    assert_eq!(rig.arm_row(&first)["state"], "armed");
    let other = rig.open("https://b.example/");
    assert_eq!(
        rig.app.answer_armed_webkit_panel(
            &other,
            &UploadAsk {
                multiple: false,
                directories: false,
                origin: "https://b.example".into(),
                documents: None,
            },
        ),
        ArmedPanel::NotArmed,
        "another tab in the same window never takes an arm staged for this one"
    );
    assert_eq!(rig.arm_row(&first)["state"], "armed");
    let ArmedPanel::Chose(picked) = rig.app.answer_armed_webkit_panel(
        &tab,
        &UploadAsk {
            multiple: false,
            directories: false,
            origin: "https://a.example".into(),
            documents: None,
        },
    ) else {
        panic!("a WebKit file chooser in the tab takes the arm");
    };
    assert_eq!(picked.len(), 1);
    assert!(picked[0].ends_with("/0/report.pdf"));
    assert_eq!(rig.arm_row(&first)["state"], "answered");
    let second = arm(&mut rig);
    assert_eq!(
        rig.app.answer_armed_webkit_panel(
            &tab,
            &UploadAsk {
                multiple: false,
                directories: false,
                origin: "https://a.example".into(),
                documents: Some(99),
            },
        ),
        ArmedPanel::NotArmed,
        "a native WebKit commit ends the arm before any queued event runs"
    );
    assert_eq!(rig.arm_row(&second)["reason"], "navigated");
}

#[test]
fn files_arm_upload_refuses_bad_paths_and_tabs_before_copying_anything() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let tab = rig.open("https://a.example/");
    let refused = |rig: &mut Rig, paths: Value| {
        rig.error(
            "files.armUpload",
            json!({ "tab": tab.as_str(), "paths": paths }),
        )
    };
    assert_eq!(
        refused(&mut rig, json!(["relative.txt"])),
        err("bad_request", "relative.txt isn't an absolute path.")
    );
    assert_eq!(
        refused(&mut rig, json!(["/a/../etc/passwd"])),
        err("bad_request", "a path can't step through . or ...")
    );
    assert_eq!(
        refused(&mut rig, json!(["/a\nb"])),
        err("bad_request", "a path can't hold a NUL or a line break.")
    );
    assert_eq!(
        refused(&mut rig, json!([format!("/{}", "x".repeat(1100))])),
        err("bad_request", "a path is at most 1024 bytes.")
    );
    let gone = text(&real.join("gone.txt"));
    assert_eq!(
        refused(&mut rig, json!([gone])),
        err("bad_request", &format!("{gone} doesn't exist."))
    );
    assert_eq!(
        refused(&mut rig, json!([text(&real)])),
        err(
            "bad_request",
            &format!(
                "{} is a folder; only files can be armed for upload.",
                text(&real)
            )
        )
    );
    assert_eq!(refused(&mut rig, json!([])).0, "bad_request");
    assert_eq!(
        rig.error(
            "files.armUpload",
            json!({ "tab": "nope", "paths": ["/tmp/x"] })
        ),
        err(
            "no_window",
            "There's no tab nope the ardia command can use."
        )
    );
    assert_eq!(
        rig.error(
            "files.armUpload",
            json!({ "tab": tab.as_str(), "paths": ["/tmp/x"], "seconds": 601 })
        )
        .0,
        "bad_request"
    );
    let private = rig.open_window(ardia_state::windows::WindowKind::Incognito);
    let private_tab = rig.first_tab(&private);
    assert_eq!(
        rig.error(
            "files.armUpload",
            json!({ "tab": private_tab.as_str(), "paths": ["/tmp/x"] })
        )
        .0,
        "no_window"
    );
    let copies = rig._dir.path().join("file-arms");
    let left = std::fs::read_dir(&copies).map_or(0, |entries| entries.count());
    assert_eq!(left, 0, "nothing was copied");
    assert_eq!(rig.result("files.arms", json!({})), json!({ "items": [] }));
}

#[test]
fn files_disarm_and_closing_the_tab_end_arms_and_drop_their_copies() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let a = real.join("a.txt");
    let b = real.join("b.txt");
    std::fs::write(&a, "a").expect("write");
    std::fs::write(&b, "b").expect("write");
    let tab = rig.open("https://a.example/");
    let sibling = rig.open("https://b.example/");
    let one = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&a)] }),
    );
    let (code, message) = rig.error(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&b)] }),
    );
    assert_eq!(code, "refused");
    assert_eq!(
        message,
        format!(
            "Upload arm {} already waits in this tab; clear it with files.disarm first.",
            one["arm"].as_str().unwrap()
        )
    );
    let beside = rig.result(
        "files.armUpload",
        json!({ "tab": sibling.as_str(), "paths": [text(&b)] }),
    );
    assert_eq!(beside["state"], "armed", "a sibling tab arms on its own");
    rig.result("files.disarm", json!({ "arms": [beside["arm"]] }));
    let folder = rig.result(
        "files.armDownload",
        json!({ "path": text(&real), "once": false }),
    );
    assert_eq!(folder["folder"], true);
    assert_eq!(folder["downloads"], json!([]));
    assert_eq!(
        rig.result("files.disarm", json!({ "arms": [one["arm"]] })),
        json!({ "cleared": 1 })
    );
    assert!(!rig.arm_copies(&one).exists(), "an unused arm's copies go");
    let two = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&b)] }),
    );
    assert!(rig.arm_copies(&two).exists());
    rig.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        })
        .expect("closed");
    for _ in 0..4 {
        rig.app.pump();
    }
    assert!(
        !rig.arm_copies(&two).exists(),
        "closing the tab drops its copies"
    );
    assert_eq!(rig.arm_row(&two)["state"], "cleared");
    assert_eq!(
        rig.result("files.disarm", json!({})),
        json!({ "cleared": 1 })
    );
    assert_eq!(
        rig.error(
            "files.armDownload",
            json!({ "path": text(&real.join("one.zip")), "once": false })
        ),
        err(
            "bad_request",
            "A download path names one file; arm again for the next one, or name a folder to keep answering."
        )
    );
}

#[test]
fn files_arm_download_moves_the_next_new_download_and_points_its_row_there() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let tab = rig.open("https://a.example/");
    let target = real.join("invoice.zip");
    let armed = rig.result(
        "files.armDownload",
        json!({ "tab": tab.as_str(), "path": text(&target) }),
    );
    assert_eq!(armed["kind"], "download");
    assert_eq!(armed["path"], json!(text(&target)));
    assert_eq!(armed["folder"], false);
    let src = real.join("Downloads");
    std::fs::create_dir(&src).expect("dir");
    let first = src.join("a.zip");
    std::fs::write(&first, "12345").expect("write");
    let start = now_ms() + 1000.0;
    rig.download("d9", &text(&first), "downloading", start);
    rig.download("d9", &text(&first), "finished", start);
    let row = rig.arm_settles(&armed, "finished");
    assert_eq!(
        row["downloads"],
        json!([{ "downloadId": "d9", "state": "finished", "path": text(&target), "bytes": 5 }])
    );
    assert_eq!(std::fs::read_to_string(&target).expect("placed"), "12345");
    assert_eq!(rig.download_path("d9"), text(&target));
    let second = src.join("b.zip");
    std::fs::write(&second, "x").expect("write");
    rig.download("d10", &text(&second), "downloading", start + 5.0);
    rig.download("d10", &text(&second), "finished", start + 5.0);
    assert!(second.exists(), "a once arm takes one download");
    assert_eq!(
        rig.arm_row(&armed)["downloads"].as_array().map(Vec::len),
        Some(1)
    );
}

#[test]
fn files_arm_download_answers_the_download_save_panel_and_places_the_file() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    rig.open("https://a.example/");
    let out = real.join("Out");
    std::fs::create_dir(&out).expect("dir");
    let armed = rig.result("files.armDownload", json!({ "path": text(&out) }));
    let window = rig.engine_window(&rig.window());
    let save = FilePanelAsk {
        save: true,
        files: true,
        name: "report.csv".into(),
        ..FilePanelAsk::default()
    };
    assert_eq!(
        rig.engine.simulate_file_panel(window, &save),
        ArmedPanel::NotArmed,
        "a save panel no download waits on isn't answered"
    );
    let start = now_ms() + 1000.0;
    rig.download("asked", "", "downloading", start);
    let titled = FilePanelAsk {
        message: true,
        ..save.clone()
    };
    assert_eq!(
        rig.engine.simulate_file_panel(window, &titled),
        ArmedPanel::NotArmed,
        "a panel with a message isn't the download picker"
    );
    let ArmedPanel::Chose(staged) = rig.engine.simulate_file_panel(window, &save) else {
        panic!("the download save panel is answered");
    };
    let staged = std::path::PathBuf::from(&staged[0]);
    let staging = staged.parent().expect("staging").to_path_buf();
    assert!(
        text(&staging).starts_with(&text(
            &out.join(format!(".ardia-arm-{}-", armed["arm"].as_str().unwrap()))
        )),
        "{}",
        staging.display()
    );
    assert_eq!(
        staged.file_name().and_then(|n| n.to_str()),
        Some("report.csv")
    );
    std::fs::write(&staged, "csv").expect("write");
    rig.download("asked", &text(&staged), "downloading", start);
    rig.download("asked", &text(&staged), "finished", start);
    let row = rig.arm_settles(&armed, "finished");
    assert_eq!(
        row["downloads"][0]["path"],
        json!(text(&out.join("report.csv")))
    );
    assert_eq!(
        std::fs::read_to_string(out.join("report.csv")).expect("placed"),
        "csv"
    );
    assert!(!staging.exists(), "the staging folder is gone");
}

#[test]
fn turning_control_off_clears_every_file_arm_and_its_copies() {
    let mut rig = files_rig();
    let (_scratch, real) = real_dir();
    let a = real.join("a.txt");
    std::fs::write(&a, "a").expect("write");
    let tab = rig.open("https://a.example/");
    let armed = rig.result(
        "files.armUpload",
        json!({ "tab": tab.as_str(), "paths": [text(&a)] }),
    );
    assert!(rig.arm_copies(&armed).exists());
    rig.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", false),
            from_sync: false,
        })
        .expect("settings");
    for _ in 0..8 {
        rig.app.pump();
    }
    assert!(
        !rig.arm_copies(&armed).exists(),
        "control off drops the copies"
    );
    assert_eq!(rig.chooser_in(&tab, None), ArmedPanel::NotArmed);
}
