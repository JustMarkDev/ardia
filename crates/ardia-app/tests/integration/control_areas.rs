use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use ardia_app::control_peer::Policy;
use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::ipc::socket::ControlServer;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::{TabId, WindowId};
use serde_json::{Value, json};

use crate::common::fresh_store;

pub(crate) struct Rig {
    pub(crate) app: Arc<AppCoordinator>,
    pub(crate) engine: Arc<MockBrowserEngine>,
    pub(crate) _dir: tempfile::TempDir,
    _server: ControlServer,
    writer: UnixStream,
    lines: Receiver<Option<Value>>,
    next_id: u64,
    _scope: Entered,
}

impl Rig {
    pub(crate) fn new() -> Self {
        Self::configured(false)
    }

    fn configured(background: bool) -> Self {
        let scope = ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let store = Arc::new(fresh_store("areas"));
        let config = CoordinatorConfig {
            data_dir: Some(dir.path().to_path_buf()),
            background,
            ..CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, shared, config);
        app.set_waker(|| {});
        app.start();
        app.pump();
        app.set_control_policy(Policy {
            same_user_is_enough: true,
            ..Policy::default()
        });
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", true),
            from_sync: false,
        })
        .expect("settings");
        for _ in 0..8 {
            app.pump();
        }
        let path = dir.path().join("ArdiaControl.sock");
        let server = ControlServer::start(path.clone(), &app).expect("server");
        let stream = UnixStream::connect(&path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("timeout");
        let writer = stream.try_clone().expect("clone");
        let (send, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).unwrap_or(0);
                let parsed = (read > 0).then(|| serde_json::from_str(&line).expect("json"));
                let ended = parsed.is_none();
                if send.send(parsed).is_err() || ended {
                    return;
                }
            }
        });
        let mut rig = Self {
            app,
            engine,
            _dir: dir,
            _server: server,
            writer,
            lines,
            next_id: 0,
            _scope: scope,
        };
        rig.result("hello", json!({ "protocol": 4 }));
        rig
    }

    fn reply(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let line = json!({ "id": self.next_id, "method": method, "params": params });
        writeln!(self.writer, "{line}").expect("write");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            self.app.poll_parked();
            if let Ok(reply) = self.lines.try_recv() {
                let reply = reply.unwrap_or_else(|| {
                    panic!(
                        "the socket closed while {method} waited for its reply (cliControl {})",
                        self.app.store().snapshot().settings.cli_control
                    )
                });
                assert_eq!(reply["id"], json!(self.next_id));
                return reply;
            }
            assert!(Instant::now() < deadline, "no reply to {method}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn result(&mut self, method: &str, params: Value) -> Value {
        let reply = self.reply(method, params);
        assert!(
            reply.get("error").is_none(),
            "{method} failed: {}",
            reply["error"]
        );
        reply["result"].clone()
    }

    fn until<T>(&mut self, what: &str, mut ready: impl FnMut(&mut Self) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.app.pump();
            self.app.poll_parked();
            if let Some(found) = ready(self) {
                return found;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ask_then_hang_up(&mut self, method: &str, params: Value) {
        self.app.hold_confirmations();
        let path = self._dir.path().join("ArdiaControl.sock");
        let mut leaving = UnixStream::connect(path).expect("connect");
        let line = json!({ "id": 1, "method": method, "params": params });
        writeln!(leaving, "{line}").expect("write");
        self.until("the question", |rig| {
            (rig.app.held_confirmations() == 1).then_some(())
        });
        drop(leaving);
        self.until("the question to close with its program", |rig| {
            (rig.app.held_confirmations() == 0).then_some(())
        });
        self.app.answer_held_confirmations(true);
        self.app.pump();
        self.app.poll_parked();
    }

    fn reply_answering(&mut self, method: &str, params: Value, yes: bool) -> Value {
        self.app.hold_confirmations();
        self.next_id += 1;
        let line = json!({ "id": self.next_id, "method": method, "params": params });
        writeln!(self.writer, "{line}").expect("write");
        self.until("the question", |rig| {
            (rig.app.held_confirmations() == 1).then_some(())
        });
        self.app.answer_held_confirmations(yes);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            self.app.poll_parked();
            if let Ok(reply) = self.lines.try_recv() {
                let reply = reply.unwrap_or_else(|| {
                    panic!(
                        "the socket closed while {method} waited for its reply (cliControl {})",
                        self.app.store().snapshot().settings.cli_control
                    )
                });
                assert_eq!(reply["id"], json!(self.next_id));
                return reply;
            }
            assert!(Instant::now() < deadline, "no reply to {method}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn error(&mut self, method: &str, params: Value) -> (String, String) {
        let reply = self.reply(method, params);
        let error = &reply["error"];
        assert!(error.is_object(), "{method} should fail: {reply}");
        (
            error["code"].as_str().unwrap_or_default().to_owned(),
            error["message"].as_str().unwrap_or_default().to_owned(),
        )
    }

    pub(crate) fn window(&self) -> WindowId {
        let state = self.app.store().snapshot();
        state.window_order[0].clone()
    }

    pub(crate) fn open(&self, url: &str) -> TabId {
        let outcome = self
            .app
            .dispatch_action(Action::NewTab {
                window: self.window(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .expect("tab");
        self.app.pump();
        outcome.tab.expect("tab id")
    }
}

pub(crate) fn err(code: &str, message: &str) -> (String, String) {
    (code.into(), message.into())
}

#[test]
fn splits_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let a = rig.open("https://a.example/");
    let b = rig.open("https://b.example/");
    let c = rig.open("https://c.example/");
    assert_eq!(rig.result("splits.list", json!({})), json!([]));
    assert_eq!(
        rig.error("splits.create", json!({ "tabs": [a.as_str()] })),
        err("bad_request", "splits.create: tabs needs at least 2 items.")
    );
    assert_eq!(
        rig.error("splits.create", json!({ "tabs": [a.as_str(), a.as_str()] })),
        err("bad_request", "A tab can be in a split once.")
    );
    assert_eq!(
        rig.error("splits.create", json!({ "tabs": [a.as_str(), "nope"] })),
        err(
            "no_window",
            "There's no tab nope the ardia command can use."
        )
    );
    let made = rig.result(
        "splits.create",
        json!({ "tabs": [a.as_str(), b.as_str()], "orientation": "horizontal" }),
    );
    let split = made["id"].as_str().expect("id").to_owned();
    assert_eq!(made["window"], json!(rig.window().as_str()));
    assert_eq!(made["orientation"], "horizontal");
    assert_eq!(made["tabs"], json!([a.as_str(), b.as_str()]));
    assert_eq!(made["panes"][0]["tab"], json!(a.as_str()));
    assert_eq!(
        rig.error("splits.create", json!({ "tabs": [a.as_str(), c.as_str()] })),
        err(
            "bad_request",
            &format!("Tab {a} is already in split {split}.")
        )
    );
    assert_eq!(rig.result("splits.list", json!({})), json!([made]));
    let resized = rig.result("splits.resize", json!({ "split": split, "sizes": [1, 3] }));
    assert_eq!(resized["panes"][0]["size"], json!(0.25));
    assert_eq!(resized["panes"][1]["size"], json!(0.75));
    assert_eq!(
        rig.error(
            "splits.resize",
            json!({ "split": split, "sizes": [1, 2, 3] })
        ),
        err("bad_request", &format!("Split {split} has 2 panes."))
    );
    let flipped = rig.result("splits.flip", json!({ "split": split }));
    assert_eq!(flipped["tabs"], json!([b.as_str(), a.as_str()]));
    let stacked = rig.result(
        "splits.setOrientation",
        json!({ "split": split, "orientation": "vertical" }),
    );
    assert_eq!(stacked["orientation"], "vertical");
    let again = rig.result(
        "splits.setOrientation",
        json!({ "split": split, "orientation": "vertical" }),
    );
    assert_eq!(again["orientation"], "vertical");
    assert_eq!(
        rig.error("splits.removeTab", json!({ "tab": c.as_str() })),
        err("bad_request", &format!("Tab {c} isn't in a split."))
    );
    assert_eq!(
        rig.result("splits.removeTab", json!({ "tab": a.as_str() })),
        json!({ "ok": true })
    );
    assert_eq!(rig.result("splits.list", json!({})), json!([]));
    assert_eq!(
        rig.error("splits.separate", json!({ "split": split })),
        err("no_window", &format!("There's no split {split}."))
    );
    let made = rig.result("splits.create", json!({ "tabs": [b.as_str(), c.as_str()] }));
    assert_eq!(made["orientation"], "horizontal");
    assert_eq!(
        rig.result("splits.separate", json!({ "split": made["id"] })),
        json!({ "ok": true })
    );
    assert_eq!(
        rig.error("splits.list", json!({ "window": "w-nope" })),
        err(
            "no_window",
            "There's no window w-nope the ardia command can use."
        )
    );
    let listed = rig.result("methods", json!({}));
    let names: Vec<&str> = listed
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(|m| m["name"].as_str())
        .collect();
    for name in [
        "splits.list",
        "splits.create",
        "splits.separate",
        "splits.removeTab",
        "splits.resize",
        "splits.flip",
        "splits.setOrientation",
    ] {
        assert!(names.contains(&name), "methods lists {name}");
    }
}

#[test]
fn peeks_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let source = rig.open("https://a.example/");
    rig.app
        .dispatch_action(Action::ActivateTab {
            tab: source.clone(),
        })
        .expect("activate");
    assert_eq!(rig.result("peek.list", json!({})), json!([]));
    assert_eq!(
        rig.error(
            "peek.open",
            json!({ "tab": source.as_str(), "url": "ardia://newtab" })
        ),
        err("refused", "Peek shows a page, not a New Tab.")
    );
    assert_eq!(
        rig.error("peek.close", json!({ "tab": source.as_str() })),
        err("bad_request", &format!("Tab {source} has no peek."))
    );
    let opened = rig.result(
        "peek.open",
        json!({ "tab": source.as_str(), "url": "https://peek.example/" }),
    );
    assert_eq!(opened["source"], json!(source.as_str()));
    let peek = opened["tab"].as_str().expect("peek tab").to_owned();
    let listed = rig.result("peek.list", json!({}));
    assert_eq!(listed[0]["source"], json!(source.as_str()));
    assert_eq!(listed[0]["tab"], json!(peek));
    assert_eq!(listed[0]["url"], "https://peek.example/");
    assert_eq!(listed[0]["window"], json!(rig.window().as_str()));
    assert_eq!(
        rig.result("peek.close", json!({ "tab": source.as_str() })),
        json!({ "ok": true })
    );
    assert_eq!(rig.result("peek.list", json!({})), json!([]));
    let window = rig.window();
    assert_eq!(
        rig.error("peek.toTab", json!({ "window": window.as_str() })),
        err(
            "failed",
            &format!("Ardia didn't do that: window {window} has no peek shown.")
        )
    );
    let opened = rig.result(
        "peek.open",
        json!({ "tab": source.as_str(), "url": "https://peek.example/two" }),
    );
    let kept = rig.result("peek.toTab", json!({ "window": window.as_str() }));
    assert_eq!(kept["tab"], opened["tab"]);
    let state = rig.app.store().snapshot();
    let tab = state
        .tab(kept["tab"].as_str().expect("tab"))
        .expect("kept tab");
    assert!(!tab.live.peek);
    assert_eq!(
        state
            .window(window.as_str())
            .and_then(|w| w.active_tab().cloned()),
        Some(tab.id.clone())
    );
}

#[test]
fn settings_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let got = rig.result(
        "settings.get",
        json!({ "keys": ["tabLayout", "searchEngine"] }),
    );
    assert_eq!(got.as_object().map(|o| o.len()), Some(2));
    assert_eq!(
        rig.error("settings.get", json!({ "keys": ["nope", "alsoNope"] })),
        err("bad_request", "Not settings: nope, alsoNope.")
    );
    let schema = rig.result("settings.schema", json!({}));
    let cli = schema
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["key"] == "cliControl")
        .expect("cliControl row");
    assert_eq!(cli["default"], true);
    assert_eq!(cli["writable"], false);
    assert_eq!(
        cli["why"],
        "cliControl is set with nothing: the ardia command can't switch its own control"
    );
    assert_eq!(
        rig.error("settings.set", json!({ "values": { "cliControl": false } })),
        err(
            "refused",
            "cliControl is set with nothing: the ardia command can't switch its own control."
        )
    );
    assert_eq!(
        rig.error(
            "settings.set",
            json!({ "values": { "tabLayout": "diagonal" } })
        ),
        err(
            "bad_request",
            "settings.set: tabLayout must be sidebar or top"
        )
    );
    let set = rig.result("settings.set", json!({ "values": { "tabLayout": "top" } }));
    assert_eq!(set["values"]["tabLayout"], "top");
    assert!(
        set["changed"]
            .as_array()
            .expect("changed")
            .iter()
            .any(|k| k == "tabLayout")
    );
    let again = rig.result("settings.set", json!({ "values": { "tabLayout": "top" } }));
    assert_eq!(again["changed"], json!([]));
    let reset = rig.result("settings.reset", json!({ "keys": ["tabLayout"] }));
    assert_eq!(reset["values"]["tabLayout"], "sidebar");
    assert_eq!(
        rig.error(
            "settings.set",
            json!({ "values": { "newTabUrl": "javascript:alert(1)" } })
        ),
        err(
            "bad_request",
            "settings.set: newTabUrl: a New Tab page is an http or https address, about:blank, an extension page or an Ardia page"
        )
    );
}

#[test]
fn setting_the_current_tab_layout_moves_a_window_with_its_own_layout() {
    use ardia_state::model::TabLayout;
    let mut rig = Rig::new();
    let window = rig.window();
    rig.app
        .dispatch_action(Action::SetTabLayout {
            window: Some(window.clone()),
            layout: TabLayout::Top,
        })
        .expect("own layout");
    let set = rig.result(
        "settings.set",
        json!({ "values": { "tabLayout": "sidebar" } }),
    );
    assert_eq!(set["changed"], json!(["tabLayout"]));
    let state = rig.app.store().snapshot();
    assert_eq!(state.windows[&window].tab_layout, None);
    assert_eq!(state.tab_layout(window.as_str()), TabLayout::Sidebar);
    let again = rig.result(
        "settings.set",
        json!({ "values": { "tabLayout": "sidebar" } }),
    );
    assert_eq!(again["changed"], json!([]));
}

#[test]
fn search_engines_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let engines = rig.result("search.engines", json!({}));
    let google = engines
        .as_array()
        .expect("engines")
        .iter()
        .find(|e| e["id"] == "google")
        .expect("google")
        .clone();
    assert_eq!(google["custom"], false);
    assert_eq!(
        rig.error("search.remove", json!({ "id": "google" })),
        err(
            "refused",
            "Google is built in; only engines added in Settings can be removed."
        )
    );
    assert_eq!(
        rig.error("search.setDefault", json!({ "id": "nope" })),
        err("no_window", "There's no search engine nope.")
    );
    assert_eq!(
        rig.error(
            "search.add",
            json!({ "name": "W", "keyword": "w", "url": "https://w.example/?q=" })
        ),
        err(
            "bad_request",
            "The URL must contain %s where the search terms go."
        )
    );
    let made = rig.result(
        "search.add",
        json!({ "name": "W", "keyword": "w", "url": "https://w.example/?q=%s" }),
    );
    assert_eq!(made["custom"], true);
    assert_eq!(made["keyword"], "w");
    let id = made["id"].clone();
    let renamed = rig.result("search.update", json!({ "id": id, "name": "Wiki" }));
    assert_eq!(renamed["name"], "Wiki");
    assert_eq!(renamed["url"], "https://w.example/?q=%s");
    let chosen = rig.result("search.setDefault", json!({ "id": id }));
    assert_eq!(chosen["default"], true);
    assert_eq!(
        rig.result("search.remove", json!({ "id": id })),
        json!({ "ok": true })
    );
    assert!(
        !rig.result("search.engines", json!({}))
            .as_array()
            .expect("engines")
            .iter()
            .any(|e| e["id"] == id)
    );
}

#[test]
fn first_bookmark_folder_reply_can_parent_a_link() {
    let mut rig = Rig::new();
    rig.engine.gate().hold_services(&["ac_bookmarks_tree"]);
    let profile = rig.result("profiles.create", json!({ "name": "Work" }));
    let folder = rig.result(
        "bookmarks.addFolder",
        json!({ "profile": profile["id"], "title": "Gmail" }),
    );
    assert_eq!(folder["title"], "Gmail");
    let link = rig.result(
        "bookmarks.add",
        json!({ "parent": folder["id"], "url": "https://mail.example/" }),
    );
    let tree = rig.result("bookmarks.tree", json!({ "profile": profile["id"] }));
    assert_eq!(folder["parent"], tree["bar"]["id"]);
    let stored = &tree["bar"]["children"][0];
    assert_eq!(folder["id"], stored["id"]);
    assert_eq!(link, stored["children"][0]);
}

#[test]
fn first_bookmark_link_reply_is_the_stored_link() {
    let mut rig = Rig::new();
    rig.engine.gate().hold_services(&["ac_bookmarks_tree"]);
    let profile = rig.result("profiles.create", json!({ "name": "Work" }));
    let link = rig.result(
        "bookmarks.add",
        json!({ "profile": profile["id"], "url": "https://mail.example/" }),
    );
    let tree = rig.result("bookmarks.tree", json!({ "profile": profile["id"] }));
    assert_eq!(link, tree["bar"]["children"][0]);
}

#[test]
fn bookmarks_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let made = rig.result(
        "bookmarks.add",
        json!({ "url": "https://a.example/", "title": "A" }),
    );
    assert_eq!(made["kind"], "url");
    assert_eq!(made["title"], "A");
    let a = made["id"].clone();
    let bar = made["parent"].clone();
    let folder = rig.result("bookmarks.addFolder", json!({ "title": "F" }));
    assert_eq!(folder["children"], 0);
    let f = folder["id"].clone();
    assert_eq!(
        rig.error("bookmarks.add", json!({ "url": "ardia://newtab" })),
        err("refused", "A bookmark needs a page.")
    );
    assert_eq!(
        rig.error(
            "bookmarks.add",
            json!({ "url": "https://b.example/", "parent": a })
        ),
        err(
            "bad_request",
            &format!("{} is a link, not a folder.", a.as_str().unwrap())
        )
    );
    let moved = rig.result("bookmarks.move", json!({ "ids": [a], "parent": f }));
    assert_eq!(moved["children"][0]["id"], a);
    assert_eq!(
        rig.error("bookmarks.move", json!({ "ids": [f], "parent": f })),
        err(
            "bad_request",
            &format!("{} can't go inside itself.", f.as_str().unwrap())
        )
    );
    let tree = rig.result("bookmarks.tree", json!({}));
    assert_eq!(tree["bar"]["id"], bar);
    assert_eq!(tree["truncated"], false);
    let found = rig.result("bookmarks.search", json!({ "query": "a.exa" }));
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["folderPath"][1], "F");
    let updated = rig.result("bookmarks.update", json!({ "id": a, "title": "AA" }));
    assert_eq!(updated["title"], "AA");
    assert_eq!(
        rig.error("bookmarks.addFolder", json!({ "title": "  " })),
        err("bad_request", "A folder needs a name.")
    );
    assert_eq!(
        rig.error("bookmarks.update", json!({ "id": f, "title": " \t" })),
        err("bad_request", "A folder needs a name.")
    );
    let untitled = rig.result("bookmarks.update", json!({ "id": a, "title": "   " }));
    assert_eq!(untitled["title"], "");
    let renamed = rig.result("bookmarks.update", json!({ "id": a, "title": "AA" }));
    assert_eq!(renamed["title"], "AA");
    assert_eq!(
        rig.error(
            "bookmarks.update",
            json!({ "id": f, "url": "https://x.example/" })
        ),
        err("bad_request", "A folder has no URL.")
    );
    assert_eq!(
        rig.error("bookmarks.remove", json!({ "ids": [bar] })),
        err(
            "refused",
            &format!("{} is a root folder.", bar.as_str().unwrap())
        )
    );
    assert_eq!(
        rig.result("bookmarks.remove", json!({ "ids": [f] })),
        json!({ "removed": 1 })
    );
    assert_eq!(
        rig.error("bookmarks.get", json!({ "id": a })),
        err(
            "no_window",
            &format!("There's no bookmark {}.", a.as_str().unwrap())
        )
    );
}

#[test]
fn profiles_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let listed = rig.result("profiles.list", json!({}));
    assert_eq!(listed.as_array().map(Vec::len), Some(1));
    assert_eq!(listed[0]["default"], true);
    assert_eq!(
        rig.error("profiles.create", json!({ "name": "  " })),
        err("bad_request", "name is 1 to 200 characters.")
    );
    let made = rig.result(
        "profiles.create",
        json!({ "name": " Work ", "color": "blue" }),
    );
    assert_eq!(made["name"], "Work");
    let work = made["id"].clone();
    let renamed = rig.result("profiles.update", json!({ "profile": work, "name": "Job" }));
    assert_eq!(renamed["name"], "Job");
    assert_eq!(
        rig.error("profiles.update", json!({ "profile": work })),
        err(
            "bad_request",
            "profiles.update needs name, icon, pinnedCollapsed, shareTopApps or syncTabs."
        )
    );
    assert_eq!(
        rig.error(
            "profiles.setLook",
            json!({ "profile": work, "theme": "red" })
        ),
        err(
            "bad_request",
            "theme is a #rrggbb colour, a theme object, or null."
        )
    );
    let first = listed[0]["id"].clone();
    let order = rig.result("profiles.reorder", json!({ "profiles": [work, first] }));
    assert_eq!(order[0]["id"], work);
    assert_eq!(
        rig.error("profiles.reorder", json!({ "profiles": [work] })),
        err(
            "bad_request",
            &format!(
                "profiles lists every profile once: {}, {}.",
                work.as_str().unwrap(),
                first.as_str().unwrap()
            )
        )
    );
    let chosen = rig.result("profiles.setDefault", json!({ "profile": work }));
    assert_eq!(chosen["default"], true);
    assert_eq!(
        rig.error("profiles.setDefault", json!({ "profile": "nope" })),
        err("no_window", "There's no profile nope.")
    );
}

#[test]
fn tile_folders_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let a = rig.open("https://a.example/");
    let b = rig.open("https://b.example/");
    let c = rig.open("https://c.example/");
    assert_eq!(rig.result("pins.folders", json!({})), json!([]));
    let made = rig.result(
        "pins.createFolder",
        json!({ "tabs": [a.as_str(), b.as_str()], "name": "Apps" }),
    );
    assert_eq!(made["name"], "Apps");
    assert_eq!(made["label"], "Apps");
    assert_eq!(made["tabs"], json!([a.as_str(), b.as_str()]));
    let folder = made["id"].clone();
    assert_eq!(rig.result("pins.folders", json!({}))[0]["id"], folder);
    let grown = rig.result(
        "pins.addToFolder",
        json!({ "folder": folder, "tabs": [c.as_str()] }),
    );
    assert_eq!(grown["tabs"].as_array().map(Vec::len), Some(3));
    let renamed = rig.result("pins.renameFolder", json!({ "folder": folder, "name": "" }));
    assert_eq!(renamed["label"], "Folder");
    assert_eq!(
        rig.result("pins.removeFromFolder", json!({ "tabs": [c.as_str()] })),
        json!({ "ok": true })
    );
    assert_eq!(
        rig.error("pins.removeFromFolder", json!({ "tabs": [c.as_str()] })),
        err("bad_request", &format!("{c} isn't in a tile folder."))
    );
    let removed = rig.result("pins.removeFolder", json!({ "folder": folder }));
    assert_eq!(removed["ok"], true);
    assert_eq!(
        rig.error(
            "pins.renameFolder",
            json!({ "folder": folder, "name": "x" })
        ),
        err(
            "no_window",
            &format!("There's no tile folder {}.", folder.as_str().unwrap())
        )
    );
}

#[test]
fn downloads_list_and_clear_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let listed = rig.result("downloads.list", json!({}));
    assert_eq!(
        listed,
        json!({ "items": [], "total": 0, "nextOffset": null })
    );
    assert_eq!(
        rig.error("downloads.remove", json!({ "id": "d1" })),
        err("no_window", "There's no download d1.")
    );
    assert_eq!(
        rig.result("downloads.clear", json!({})),
        json!({ "removed": 0 })
    );
    assert_eq!(
        rig.error("downloads.list", json!({ "state": "lost" })),
        err(
            "bad_request",
            "downloads.list: state must be one of: downloading, finished, failed, cancelled."
        )
    );
}

#[test]
fn sync_refuses_like_the_old_socket_while_it_is_off() {
    let mut rig = Rig::new();
    let status = rig.result("sync.status", json!({}));
    assert_eq!(status["enabled"], false);
    assert_eq!(
        rig.error("sync.setType", json!({ "type": "nope", "on": true }))
            .0,
        "bad_request"
    );
    let (code, message) = rig.error("sync.devices", json!({}));
    assert_eq!(code, "refused");
    assert!(
        message == "Sync isn't available in this build of Ardia."
            || message == "Sync is off; turn it on in Settings › General before listing devices.",
        "{message}"
    );
}

#[test]
fn a_synced_profile_from_another_device_is_added_and_removed_through_the_socket() {
    use ardia_app::sync_engine::ui_bridge;
    use ardia_ui::sync_api::{SyncAction, SyncAnswer};
    let mut rig = Rig::new();
    let folder = tempfile::tempdir().expect("sync folder");
    let mut turned = ui_bridge::action(
        &rig.app,
        SyncAction::TurnOn {
            folder: folder.path().join("Ardia Sync").display().to_string(),
        },
    );
    let answer = rig.until("sync to turn on", |_| turned.try_recv().ok().flatten());
    assert!(matches!(answer, SyncAnswer::Done), "{answer:?}");
    rig.until("sync to be running", |rig| {
        let status = rig.result("sync.status", json!({}));
        (status["enabled"] == true && status["status"] == "updated").then_some(())
    });
    let cycle = |rig: &mut Rig| {
        let before = rig.result("sync.status", json!({}))["lastSyncedAt"].as_f64();
        let mut ran = ui_bridge::action(&rig.app, SyncAction::SyncNow);
        rig.until("a sync cycle to be asked for", |_| {
            ran.try_recv().ok().flatten()
        });
        rig.until("a sync cycle to finish", |rig| {
            let after = rig.result("sync.status", json!({}))["lastSyncedAt"].as_f64();
            (after.is_some() && after > before).then_some(())
        });
    };
    let made = rig.result("profiles.create", json!({ "name": "Work" }));
    let work = made["id"].as_str().expect("a profile id").to_owned();
    cycle(&mut rig);
    cycle(&mut rig);
    let offered = |rig: &mut Rig| -> Option<String> {
        rig.result("sync.status", json!({}))["remoteProfiles"]
            .as_array()?
            .iter()
            .find(|p| p["name"] == "Work")
            .and_then(|p| p["syncId"].as_str().map(str::to_owned))
    };
    let delete = |rig: &mut Rig, id: &str| {
        rig.app
            .dispatch_action(Action::DeleteProfile {
                profile: ardia_state::ProfileId::from(id),
            })
            .expect("delete");
        cycle(rig);
        cycle(rig);
    };
    delete(&mut rig, &work);
    let sync_id = rig.until("Work to be offered", offered);

    let added = rig.result("sync.addRemoteProfile", json!({ "syncId": sync_id }));
    let profile = added["profile"]
        .as_str()
        .expect("the new profile's id")
        .to_owned();
    assert!(
        added["profiles"].get(&profile).is_some(),
        "the reply lists the new profile: {added}"
    );
    let listed = rig.result("profiles.list", json!({}));
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == profile.as_str() && p["name"] == "Work"),
        "{listed}"
    );
    assert_eq!(offered(&mut rig), None, "Work isn't offered once it's here");
    assert_eq!(
        rig.error("sync.addRemoteProfile", json!({ "syncId": "nope" }))
            .0,
        "no_window"
    );

    delete(&mut rig, &profile);
    let sync_id = rig.until("Work to be offered again", offered);
    let kept = rig.reply_answering(
        "sync.removeRemoteProfile",
        json!({ "syncId": sync_id }),
        false,
    );
    assert_eq!(kept["result"]["removed"], false, "{kept}");
    assert_eq!(
        offered(&mut rig).as_deref(),
        Some(sync_id.as_str()),
        "Cancel keeps it"
    );
    rig.ask_then_hang_up("sync.removeRemoteProfile", json!({ "syncId": sync_id }));
    assert_eq!(
        offered(&mut rig).as_deref(),
        Some(sync_id.as_str()),
        "a yes for a program that left removes nothing"
    );
    let removed = rig.reply_answering(
        "sync.removeRemoteProfile",
        json!({ "syncId": sync_id }),
        true,
    );
    assert_eq!(removed["result"]["removed"], true, "{removed}");
    cycle(&mut rig);
    assert_eq!(offered(&mut rig), None, "Remove takes it off the list");
    assert_eq!(
        rig.error("sync.removeRemoteProfile", json!({ "syncId": sync_id }))
            .0,
        "no_window"
    );
}

#[test]
fn a_question_nobody_can_see_is_refused_rather_than_read_as_cancel() {
    let mut rig = Rig::configured(true);
    let made = rig.result("profiles.create", json!({ "name": "Work" }));
    let id = made["id"].as_str().expect("a profile id").to_owned();
    let (code, message) = rig.error("profiles.delete", json!({ "profile": id }));
    assert_eq!(code, "refused", "{message}");
    assert!(
        message.contains("nobody can see that question"),
        "{message}"
    );
    assert!(
        rig.app
            .store()
            .snapshot()
            .profiles
            .contains_key(&ardia_state::ProfileId::from(id.as_str())),
        "the profile is still there"
    );
}

#[test]
fn adding_and_removing_a_profile_from_other_devices_take_a_sync_id_and_refuse_while_sync_is_off() {
    let mut rig = Rig::new();
    let methods = rig.result("methods", json!({}));
    for name in ["sync.addRemoteProfile", "sync.removeRemoteProfile"] {
        let method = methods
            .as_array()
            .and_then(|all| all.iter().find(|m| m["name"] == name))
            .unwrap_or_else(|| panic!("{name} is listed"));
        assert_eq!(method["mutates"], true, "{name}");
        assert_eq!(method["params"]["required"], json!(["syncId"]), "{name}");
        assert_eq!(method["params"]["additionalProperties"], false, "{name}");
        assert_eq!(rig.error(name, json!({})).0, "bad_request", "{name}");
        assert_eq!(
            rig.error(name, json!({ "syncId": "x", "profile": "default" }))
                .0,
            "bad_request",
            "{name} takes nothing it doesn't list"
        );
    }
    for (name, doing) in [
        (
            "sync.addRemoteProfile",
            "adding a profile from your other devices",
        ),
        ("sync.removeRemoteProfile", "removing a profile from sync"),
    ] {
        let (code, message) = rig.error(name, json!({ "syncId": "work" }));
        assert_eq!(code, "refused", "{name}");
        assert!(
            message == "Sync isn't available in this build of Ardia."
                || message
                    == format!("Sync is off; turn it on in Settings › General before {doing}."),
            "{name}: {message}"
        );
    }
}

#[test]
fn live_folders_check_params_like_the_old_socket() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.error("live.create", json!({ "kind": "videos" })).0,
        "bad_request"
    );
    assert_eq!(
        rig.error("live.hide", json!({ "folder": "f", "items": [] })),
        err("bad_request", "live.hide: items needs at least 1 item.")
    );
    let (code, _) = rig.error("live.items", json!({ "folder": "nope" }));
    assert!(code == "no_window" || code == "failed", "{code}");
}

#[test]
fn spaces_and_tab_groups_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let a = rig.open("https://a.example/");
    let b = rig.open("https://b.example/");
    let spaces = rig.result("spaces.list", json!({}));
    assert_eq!(spaces["total"], 1);
    let space = &spaces["items"][0];
    assert_eq!(space["default"], true);
    assert_eq!(space["active"], true);
    assert_eq!(space["windowIds"], json!([rig.window().as_str()]));
    assert_eq!(space["groupCount"], 0);
    rig.app
        .dispatch_action(Action::CreateGroup {
            tabs: vec![a.clone(), b.clone()],
            name: "G".into(),
        })
        .expect("group");
    let groups = rig.result("tabGroups.list", json!({}));
    assert_eq!(groups["total"], 1);
    let group = &groups["items"][0];
    assert_eq!(group["title"], "G");
    assert_eq!(group["tabIds"], json!([a.as_str(), b.as_str()]));
    assert_eq!(group["tabs"][0]["url"], "https://a.example/");
    assert_eq!(group["windowId"], json!(rig.window().as_str()));
    assert_eq!(
        rig.error("tabGroups.list", json!({ "space": "nope" })),
        err("no_window", "There's no profile nope.")
    );
    assert_eq!(
        rig.result("spaces.list", json!({}))["items"][0]["groupCount"],
        1
    );
}

#[test]
fn shared_folders_list_nothing_without_a_bound_folder() {
    let mut rig = Rig::new();
    assert_eq!(rig.result("sharedFolders.list", json!({})), json!([]));
}

#[test]
fn air_traffic_rules_answer_like_the_old_socket() {
    let mut rig = Rig::new();
    let start = rig.result("airTraffic.rules", json!({}));
    assert_eq!(start["rules"], json!([]));
    assert_eq!(start["fallbackChosen"], false);
    assert_eq!(start["profiles"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        rig.error(
            "airTraffic.addRule",
            json!({ "when": { "kind": "site", "host": "not a site" } })
        ),
        err("bad_request", "not a site isn't a site like example.com.")
    );
    assert_eq!(
        rig.error(
            "airTraffic.addRule",
            json!({ "when": { "kind": "any", "host": "x" } })
        ),
        err("bad_request", "when of kind any takes nothing else.")
    );
    assert_eq!(
        rig.error(
            "airTraffic.addRule",
            json!({ "open": "window", "group": "g" })
        ),
        err("bad_request", "Only links opened as a tab go into a group.")
    );
    let made = rig.result(
        "airTraffic.addRule",
        json!({ "from": { "name": "Slack" }, "when": { "kind": "site", "host": "github.com" } }),
    );
    assert_eq!(made["enabled"], true);
    assert_eq!(
        made["when"],
        json!({ "kind": "site", "host": "github.com" })
    );
    assert_eq!(made["open"], "tab");
    let id = made["id"].clone();
    let second = rig.result("airTraffic.addRule", json!({}));
    let off = rig.result(
        "airTraffic.updateRule",
        json!({ "id": id, "enabled": false }),
    );
    assert_eq!(off["enabled"], false);
    assert_eq!(
        rig.error("airTraffic.updateRule", json!({ "id": id })),
        err(
            "bad_request",
            "airTraffic.updateRule needs something to change."
        )
    );
    let order = rig.result(
        "airTraffic.moveRule",
        json!({ "id": second["id"], "index": 0 }),
    );
    assert_eq!(order, json!([second["id"], id]));
    let fallback = rig.result("airTraffic.setFallback", json!({ "open": "window" }));
    assert_eq!(fallback["fallback"]["open"], "window");
    assert_eq!(
        rig.error(
            "airTraffic.setFallback",
            json!({ "open": null, "profile": null })
        ),
        err(
            "bad_request",
            "open: null clears the fallback and takes nothing else."
        )
    );
    let tested = rig.result("airTraffic.test", json!({ "url": "github.com/x" }));
    assert_eq!(tested["ok"], true);
    assert_eq!(tested["url"], "https://github.com/x");
    assert_eq!(
        rig.result("airTraffic.removeRule", json!({ "id": id })),
        json!({ "ok": true })
    );
    assert_eq!(
        rig.error("airTraffic.removeRule", json!({ "id": id })),
        err(
            "no_window",
            &format!("There's no Air Traffic rule {}.", id.as_str().unwrap())
        )
    );
}
