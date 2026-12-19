use super::*;

impl Harness {
    fn pump_thread<T>(&self, handle: std::thread::JoinHandle<T>, secs: u64) -> T {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !handle.is_finished() && Instant::now() < deadline {
            self.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        handle.join().unwrap()
    }
}

#[test]
fn the_control_socket_speaks_json_lines() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let mode = std::fs::metadata(&path).unwrap();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
        0o600
    );
    assert!(ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).is_err());
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut ask = |line: &str| -> Value {
            writeln!(writer, "{line}").unwrap();
            let mut reply = String::new();
            reader.read_line(&mut reply).unwrap();
            serde_json::from_str(&reply).unwrap()
        };
        let mut replies = vec![
            ask(r#"{"id": 1, "method": "status"}"#),
            ask(r#"{"id": 2, "method": "new_tab", "params": {"url": "https://ipc.example"}}"#),
        ];
        let tab = replies[1]["result"]["tab"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        for req in [
            json!({"id": 3, "method": "navigate", "params": {"tab": tab, "url": "https://ipc.example/next"}}).to_string(),
            r#"{"id": 4, "method": "list_tabs"}"#.into(),
            r#"{"id": 5, "method": "eval_command", "params": {"command": "reload"}}"#.into(),
            r#"{"id": 6, "method": "navigate", "params": {"tab": "missing", "url": "https://x.example"}}"#.into(),
            r#"{"id": 7, "method": "teleport"}"#.into(),
            "{not json".into(),
            r#"{"id": 9, "method": "status", "params": [1]}"#.into(),
            r#"{"id": 10, "method": "open_url", "params": {}}"#.into(),
            json!({"id": 11, "method": "close_tab", "params": {"tab": tab}}).to_string(),
            r#"{"id": 12, "method": "quit"}"#.into(),
        ] {
            replies.push(ask(&req));
        }
        replies
    });
    let replies = h.pump_thread(client, 20);
    assert_eq!(
        (
            &replies[0]["id"],
            &replies[0]["result"]["engine"],
            &replies[0]["result"]["windows"]
        ),
        (&json!(1), &json!("mock"), &json!(1))
    );
    let tab = replies[1]["result"]["tab"].as_str().unwrap().to_owned();
    assert_eq!(replies[2]["result"]["tab"], json!(tab));
    let row = replies[3]["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == json!(tab))
        .unwrap();
    assert_eq!(
        (&row["url"], &row["canGoBack"], &row["live"]),
        (
            &json!("https://ipc.example/next"),
            &json!(true),
            &json!(true)
        )
    );
    assert_eq!(replies[4]["result"]["ran"], true);
    for (idx, code) in [
        (5, "no_window"),
        (6, "unknown_method"),
        (7, "bad_request"),
        (8, "bad_request"),
        (9, "bad_request"),
    ] {
        assert_eq!(replies[idx]["error"]["code"], code);
    }
    assert_eq!(replies[10]["result"]["closed"], json!(tab));
    assert_eq!(replies[11]["result"]["quitting"], true);
    assert!(h.app.is_shutting_down() && h.state().tab(tab.as_str()).is_none());
    assert!(
        h.calls()
            .iter()
            .any(|call| matches!(call, MockCall::Tab(_, TabCommand::Reload)))
    );
    let socket = server.path().to_path_buf();
    drop(server);
    assert!(!socket.exists());
}

#[test]
fn the_socket_aliases_take_only_what_tabs_navigate_takes() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let tabs_before = h.state().tabs.len();
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut ask = |line: Value| -> Value {
            writeln!(writer, "{line}").unwrap();
            let mut reply = String::new();
            reader.read_line(&mut reply).unwrap();
            serde_json::from_str(&reply).unwrap()
        };
        let opened =
            ask(json!({"id": 1, "method": "new_tab", "params": {"url": "https://alias.example/"}}));
        let tab = opened["result"]["tab"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let refused_new_tabs: Vec<_> = [
            json!({"url": {"href": "https://object.example/"}}),
            json!({"url": 7}),
            json!({"url": "javascript:alert(1)"}),
            json!({"url": "data:text/html,hi"}),
            json!({"url": "not a url at all"}),
            json!({"url": "a".repeat(9000)}),
            json!({"background": "yes"}),
            json!({"window": 3}),
            json!({"url": "https://ok.example/", "extra": true}),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, params)| ask(json!({"id": 10 + i, "method": "new_tab", "params": params})))
        .collect();
        let refused_navigations: Vec<_> = [
            json!({"tab": tab, "url": "not a url at all"}),
            json!({"tab": tab, "url": "javascript:alert(1)"}),
            json!({"tab": tab, "url": {"href": "https://object.example/"}}),
            json!({"tab": tab, "url": ["https://list.example/"]}),
            json!({"tab": 5, "url": "https://ok.example/"}),
            json!({"tab": tab, "url": "https://ok.example/", "extra": 1}),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, params)| ask(json!({"id": 30 + i, "method": "navigate", "params": params})))
        .collect();
        let navigated = ask(
            json!({"id": 50, "method": "navigate", "params": {"tab": tab, "url": "https://alias.example/next"}}),
        );
        (
            tab,
            opened,
            refused_new_tabs,
            refused_navigations,
            navigated,
        )
    });
    let (tab, opened, refused_new_tabs, refused_navigations, navigated) = h.pump_thread(client, 20);
    assert_eq!(opened["result"]["tab"], json!(tab), "{opened}");
    for reply in refused_new_tabs.iter().chain(&refused_navigations) {
        assert!(
            matches!(
                reply["error"]["code"].as_str(),
                Some("bad_request" | "refused")
            ),
            "{reply}"
        );
    }
    assert_eq!(h.state().tabs.len(), tabs_before + 1);
    assert_eq!(navigated["result"]["tab"], json!(tab), "{navigated}");
    assert_eq!(
        h.state().tab(&tab).map(|t| t.url.as_str()),
        Some("https://alias.example/next")
    );
    drop(server);
}

#[test]
fn macos_instance_forwarding_and_devtools_endpoint() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;

    let h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let held = match ardia_app::instance::claim(dir.path()).unwrap() {
        ardia_app::instance::Claim::Ours(lock) => lock,
        ardia_app::instance::Claim::Taken { .. } => panic!("folder starts free"),
    };
    let socket = dir.path().join("ArdiaControl.sock");
    let _server = ardia_app::ipc::socket::ControlServer::start(socket.clone(), &h.app).unwrap();
    let pid = match ardia_app::instance::claim(dir.path()).unwrap() {
        ardia_app::instance::Claim::Taken { pid } => pid,
        ardia_app::instance::Claim::Ours(_) => panic!("running instance holds folder"),
    };
    assert_eq!(pid, Some(std::process::id()));
    let urls = vec!["https://handed.example/".to_owned()];
    let fwd = std::thread::spawn(move || {
        ardia_app::instance::forward(&socket, &urls, Duration::from_secs(5))
    });
    assert_eq!(h.pump_thread(fwd, 5).unwrap(), 1);
    h.pump();
    assert!(h.has_tab("https://handed.example/"));
    drop(held);

    let h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ArdiaControl.sock");
    let target = socket.clone();
    let urls = vec!["https://early.example/".to_owned()];
    let fwd = std::thread::spawn(move || {
        ardia_app::instance::forward(&target, &urls, Duration::from_secs(5))
    });
    std::thread::sleep(Duration::from_millis(400));
    assert!(!fwd.is_finished());
    let _server = ardia_app::ipc::socket::ControlServer::start(socket, &h.app).unwrap();
    assert_eq!(h.pump_thread(fwd, 5).unwrap(), 1);
    h.pump();
    assert!(h.has_tab("https://early.example/"));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ArdiaControl.json");
    let token = "t".repeat(40);
    std::fs::write(
        &file,
        json!({ "port": 9333, "generation": 2, "pid": std::process::id(), "token": token })
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let shown = file.to_string_lossy().into_owned();
    let h = Harness::with_engine(move |engine| {
        engine.set_service_handler("ac_cli_control", move |_, _| {
            Ok(json!({ "state": "on", "port": 9333, "generation": 2, "file": shown, "connections": 0 }))
        });
    });
    h.patch_settings(SettingsPatch::new().set("cliControl", true));
    let path = dir.path().join("ArdiaControl.sock");
    let _server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &h.app).unwrap();
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        writeln!(
            writer,
            r#"{{"id": 1, "method": "control.devtoolsEndpoint"}}"#
        )
        .unwrap();
        let mut reply = String::new();
        reader.read_line(&mut reply).unwrap();
        serde_json::from_str::<Value>(&reply).unwrap()
    });
    let reply = h.pump_thread(client, 20);
    assert_eq!(
        reply["result"],
        json!({ "port": 9333, "generation": 2, "token": "t".repeat(40) })
    );
}
