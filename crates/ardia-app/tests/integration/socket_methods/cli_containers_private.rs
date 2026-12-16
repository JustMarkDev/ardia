use super::*;

fn default_profile(r: &Running) -> String {
    r.app.store().snapshot().settings.default_profile_id.clone()
}

fn allow_private_windows(r: &Running) {
    r.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliPrivateWindows", true),
            from_sync: false,
        })
        .unwrap();
    pump(&r.app);
}

fn private_windows(r: &Running) -> Vec<String> {
    let state = r.app.store().snapshot();
    state
        .window_order
        .iter()
        .filter(|id| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind == WindowKind::Incognito)
        })
        .map(|id| id.to_string())
        .collect()
}

fn containers_of_window(r: &Running, window: &str) -> Vec<Option<String>> {
    let state = r.app.store().snapshot();
    state
        .window(window)
        .map(|w| {
            w.tab_ids
                .iter()
                .filter_map(|t| state.tab(t.as_str()))
                .map(|t| t.container_id.as_ref().map(|c| c.as_str().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn profiles_containers_lists_only_the_named_profile_s_containers() {
    let r = running();
    let profile = default_profile(&r);
    let (listed, missing) = r.talk(|c| {
        (
            c.call("profiles.containers", json!({})),
            c.call("profiles.containers", json!({ "profile": "nobody" })),
        )
    });
    assert_eq!(listed["result"]["profile"], profile.as_str(), "{listed}");
    let names: Vec<&str> = listed["result"]["containers"]
        .as_array()
        .expect("containers")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["Personal", "Work", "Banking", "Shopping"]);
    assert_eq!(
        listed["result"]["containers"][1]["id"],
        format!("{profile}-work")
    );
    assert_eq!(missing["error"]["code"], "no_window", "{missing}");
}

#[test]
fn windows_create_opens_its_first_tab_in_a_container_named_by_id_or_name() {
    let r = running();
    let profile = default_profile(&r);
    let work = format!("{profile}-work");
    let banking_id = format!("{profile}-banking");
    let windows_before = r.app.store().snapshot().window_order.len();
    let (by_name, by_id, unknown, empty) = r.talk(move |c| {
        (
            c.call(
                "windows.create",
                json!({ "url": "https://work.example", "container": "  work " }),
            ),
            c.call(
                "windows.create",
                json!({ "url": "https://bank.example", "container": banking_id }),
            ),
            c.call(
                "windows.create",
                json!({ "url": "https://x.example", "container": "Nowhere" }),
            ),
            c.call("windows.create", json!({ "container": "" })),
        )
    });
    let named = by_name["result"]["id"].as_str().expect("a window");
    assert_eq!(containers_of_window(&r, named), [Some(work.clone())]);
    let by_id_window = by_id["result"]["id"].as_str().expect("a window");
    assert_eq!(
        containers_of_window(&r, by_id_window),
        [Some(format!("{profile}-banking"))]
    );
    assert_eq!(unknown["error"]["code"], "no_window", "{unknown}");
    assert_eq!(empty["error"]["code"], "bad_request", "{empty}");
    assert_eq!(
        r.app.store().snapshot().window_order.len(),
        windows_before + 2,
        "a refused container opens no window"
    );
    let tab = r
        .app
        .store()
        .snapshot()
        .window(named)
        .and_then(|w| w.tab_ids.first().cloned())
        .expect("a tab")
        .to_string();
    let row = r.talk(move |c| c.call("tabs.get", json!({ "tab": tab })));
    assert_eq!(row["result"]["container"], work.as_str(), "{row}");
}

#[test]
fn apply_open_puts_tabs_in_a_container_named_by_id_or_name() {
    let r = running();
    let profile = default_profile(&r);
    let window = r.main_window().to_string();
    let shopping = format!("{profile}-shopping");
    let asked_window = window;
    let answers = r.talk(move |c| {
        (
            c.call(
                "apply",
                json!({ "ops": [{ "op": "open", "urls": ["https://a.example", "https://b.example"], "window": asked_window, "container": "BANKING" }] }),
            ),
            c.call(
                "apply",
                json!({ "ops": [{ "op": "open", "urls": ["https://c.example"], "window": asked_window, "container": shopping }] }),
            ),
            c.call(
                "apply",
                json!({ "ops": [{ "op": "open", "urls": ["https://d.example"], "window": asked_window, "container": "Nowhere" }] }),
            ),
        )
    });
    let (named, by_id, unknown) = answers;
    assert_eq!(named["result"]["ok"], true, "{named}");
    assert_eq!(by_id["result"]["ok"], true, "{by_id}");
    assert_eq!(unknown["result"]["ok"], false, "{unknown}");
    assert_eq!(unknown["result"]["error"]["code"], "no_window", "{unknown}");
    let state = r.app.store().snapshot();
    let container_of = |url: &str| {
        state
            .tabs
            .values()
            .find(|t| t.url.starts_with(url))
            .map(|t| t.container_id.as_ref().map(|c| c.as_str().to_owned()))
    };
    assert_eq!(
        container_of("https://a.example"),
        Some(Some(format!("{profile}-banking")))
    );
    assert_eq!(
        container_of("https://b.example"),
        Some(Some(format!("{profile}-banking")))
    );
    assert_eq!(
        container_of("https://c.example"),
        Some(Some(format!("{profile}-shopping")))
    );
    assert_eq!(container_of("https://d.example"), None, "nothing opened");
}

#[test]
fn a_private_window_is_refused_until_the_person_allows_it() {
    let r = running();
    let (refused, self_granted) = r.talk(|c| {
        (
            c.call(
                "windows.create",
                json!({ "private": true, "url": "https://private.example" }),
            ),
            c.call(
                "settings.set",
                json!({ "values": { "cliPrivateWindows": true } }),
            ),
        )
    });
    assert_eq!(refused["error"]["code"], "refused", "{refused}");
    assert!(
        self_granted.get("error").is_some()
            || self_granted["result"]["ok"] == false
            || self_granted["result"]["refused"].is_object(),
        "{self_granted}"
    );
    assert!(!r.app.store().snapshot().settings.cli_private_windows);
    assert!(private_windows(&r).is_empty());
    allow_private_windows(&r);
    let (opened, with_container) = r.talk(|c| {
        (
            c.call(
                "windows.create",
                json!({ "private": true, "url": "https://private.example" }),
            ),
            c.call(
                "windows.create",
                json!({ "private": true, "container": "Work" }),
            ),
        )
    });
    assert_eq!(opened["result"]["private"], true, "{opened}");
    assert_eq!(opened["result"]["kind"], "private", "{opened}");
    assert_eq!(with_container["error"]["code"], "bad_request");
}

#[test]
fn a_private_window_belongs_to_the_connection_that_opened_it() {
    let r = running();
    allow_private_windows(&r);
    let path = r.path.clone();
    let seen = r.talk(move |owner| {
        let opened = owner.call(
            "windows.create",
            json!({ "private": true, "url": "https://private.example" }),
        );
        let id = opened["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut other = Client::connect(&path);
        let other_get = other.call("windows.get", json!({ "window": id }));
        let other_close = other.call("windows.close", json!({ "window": id }));
        let other_list = other.call("windows", json!({}));
        let other_tabs = other.call("tabs.list", json!({}));
        (id, other_get, other_close, other_list, other_tabs)
    });
    let (id, other_get, other_close, other_list, other_tabs) = seen;
    assert!(!id.is_empty());
    assert_eq!(other_get["error"]["code"], "no_window", "{other_get}");
    assert_eq!(other_close["error"]["code"], "no_window", "{other_close}");
    assert!(
        !other_list.to_string().contains(&id),
        "another connection lists the private window: {other_list}"
    );
    assert!(
        !other_tabs.to_string().contains("private.example"),
        "another connection lists the private tab: {other_tabs}"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while private_windows(&r).contains(&id) && Instant::now() < deadline {
        pump(&r.app);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !private_windows(&r).contains(&id),
        "the private window outlived the connection that opened it"
    );
    let closed = r.talk(|owner| {
        let opened = owner.call("windows.create", json!({ "private": true }));
        let id = opened["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let closed = owner.call("windows.close", json!({ "window": id }));
        (id, closed)
    });
    assert_eq!(closed.1["result"]["ok"], true, "{:?}", closed.1);
    assert!(!private_windows(&r).contains(&closed.0));
}

struct Owner {
    ask: std::sync::mpsc::Sender<(String, Value)>,
    replies: std::sync::mpsc::Receiver<Value>,
    client: std::thread::JoinHandle<()>,
}

impl Owner {
    fn connect(r: &Running) -> Self {
        let path = r.path.clone();
        let (ask, asked) = std::sync::mpsc::channel::<(String, Value)>();
        let (reply, replies) = std::sync::mpsc::channel();
        let client = std::thread::spawn(move || {
            let mut client = Client::connect(&path);
            while let Ok((method, params)) = asked.recv() {
                let _ = reply.send(client.call(&method, params));
            }
        });
        Owner {
            ask,
            replies,
            client,
        }
    }

    fn send(&self, method: &str, params: Value) {
        self.ask.send((method.to_owned(), params)).unwrap();
    }

    fn reply(&self, r: &Running) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            pump(&r.app);
            r.app.poll_parked();
            if let Ok(answer) = self.replies.try_recv() {
                return answer;
            }
            assert!(Instant::now() < deadline, "no reply");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn call(&self, r: &Running, method: &str, params: Value) -> Value {
        self.send(method, params);
        self.reply(r)
    }

    fn leave(self) {
        drop(self.ask);
        self.client.join().unwrap();
    }
}

fn page_that_asks_before_leaving(r: &Running, window: &str) -> ardia_engine::EngineTabId {
    let tab = r
        .app
        .store()
        .snapshot()
        .window(window)
        .and_then(|w| w.tab_ids.first().cloned())
        .expect("a tab");
    let page = r.app.engine_tab(&tab).expect("a page");
    r.engine.set_asks_before_leaving(page, true).unwrap();
    page
}

fn answer_when_asked(r: &Running, page: ardia_engine::EngineTabId, leave: bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !r.engine.answer_leave_prompt(page, leave) {
        assert!(Instant::now() < deadline, "the page was never asked");
        pump(&r.app);
        r.app.poll_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_private_window_opens_with_the_layout_asked_for() {
    let r = running();
    allow_private_windows(&r);
    let owner = Owner::connect(&r);
    let opened = owner.call(
        &r,
        "windows.create",
        json!({ "private": true, "layout": "top" }),
    );
    let id = opened["result"]["id"]
        .as_str()
        .expect("a window")
        .to_owned();
    assert_eq!(
        r.app.store().snapshot().tab_layout(&id),
        ardia_state::model::TabLayout::Top
    );
    owner.leave();
}

#[test]
fn a_close_the_page_turns_down_keeps_the_private_window_its_owner_s() {
    let r = running();
    allow_private_windows(&r);
    let owner = Owner::connect(&r);
    let opened = owner.call(
        &r,
        "windows.create",
        json!({ "private": true, "url": "https://private.example" }),
    );
    let id = opened["result"]["id"]
        .as_str()
        .expect("a window")
        .to_owned();
    let page = page_that_asks_before_leaving(&r, &id);
    owner.send("windows.close", json!({ "window": id }));
    answer_when_asked(&r, page, false);
    let kept = owner.reply(&r);
    assert_eq!(kept["error"]["code"], "refused", "{kept}");
    assert!(private_windows(&r).contains(&id));
    owner.send("windows.close", json!({ "window": id }));
    answer_when_asked(&r, page, true);
    let closed = owner.reply(&r);
    assert_eq!(closed["result"]["ok"], true, "{closed}");
    assert!(!private_windows(&r).contains(&id));
    owner.leave();
}

#[test]
fn a_private_window_closes_when_its_owner_leaves_even_if_its_page_would_ask() {
    let r = running();
    allow_private_windows(&r);
    let owner = Owner::connect(&r);
    let opened = owner.call(
        &r,
        "windows.create",
        json!({ "private": true, "url": "https://private.example" }),
    );
    let id = opened["result"]["id"]
        .as_str()
        .expect("a window")
        .to_owned();
    let page = page_that_asks_before_leaving(&r, &id);
    owner.leave();
    let deadline = Instant::now() + Duration::from_secs(10);
    while private_windows(&r).contains(&id) && Instant::now() < deadline {
        pump(&r.app);
        r.app.poll_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !private_windows(&r).contains(&id),
        "the private window outlived its owner behind a leave prompt"
    );
    assert!(
        !r.engine.answer_leave_prompt(page, false),
        "nobody was asked"
    );
}
