use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use ardia_app::control_approvals::{FILE_NAME, load};
use ardia_app::control_doorbell::Outcome;
use ardia_app::control_doorbell::{PeerSource, PromptResult, Question, refusal};
use ardia_app::control_peer::{ControlPeer, PeerToken, Policy, Signer};
use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::coordinator::ShellEffect;
use ardia_app::ipc::socket::ControlServer;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use ardia_ui::UiHost;
use ardia_ui::settings::data::SettingsCall;
use serde_json::Value;

use crate::common::{fresh_store, poll_until};

struct FakePeers(ControlPeer);

impl PeerSource for FakePeers {
    fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        Some((self.0.clone(), PeerToken([0, 0, 0, 0, 0, 4242, 0, 1])))
    }

    fn alive(&self, _: &PeerToken) -> bool {
        true
    }
}

fn agent() -> ControlPeer {
    ControlPeer {
        pid: 4242,
        path: Some("/usr/local/bin/agent".into()),
        identifier: Some("agent".into()),
        signer: Signer::Other,
        developer: None,
        cdhash: Some("c0ffee".into()),
        hardened: false,
        bundle_name: None,
    }
}

struct Rig {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    dir: tempfile::TempDir,
    _server: ControlServer,
    _scope: Entered,
}

impl Rig {
    fn new(policy: Policy) -> Self {
        Self::with_peer(policy, agent())
    }

    fn with_peer(policy: Policy, peer: ControlPeer) -> Self {
        let scope = ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let store = Arc::new(fresh_store("doorbell"));
        let config = CoordinatorConfig {
            data_dir: Some(dir.path().to_path_buf()),
            ..CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, shared, config);
        app.set_waker(|| {});
        app.start();
        app.pump();
        app.set_control_policy(policy);
        app.set_control_peers(Arc::new(FakePeers(peer)));
        assert!(app.store().snapshot().settings.cli_control);
        let server =
            ControlServer::start(dir.path().join("ArdiaControl.sock"), &app).expect("server");
        Self {
            app,
            engine,
            dir,
            _server: server,
            _scope: scope,
        }
    }

    fn ask_status(&self) -> Receiver<Option<Value>> {
        let path = self.dir.path().join("ArdiaControl.sock");
        let (send, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let stream = UnixStream::connect(&path).expect("connect");
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut writer = stream.try_clone().expect("clone");
            let _ = writeln!(writer, r#"{{"id":1,"method":"status"}}"#);
            let mut line = String::new();
            let read = BufReader::new(stream).read_line(&mut line).unwrap_or(0);
            let _ = send.send((read > 0).then(|| serde_json::from_str(&line).expect("json")));
        });
        got
    }

    fn reply(&self, got: &Receiver<Option<Value>>) -> Option<Value> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            if let Ok(reply) = got.try_recv() {
                return reply;
            }
            assert!(Instant::now() < deadline, "no reply");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn question(&self) -> Question {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.app.pump();
            for effect in self.app.take_effects() {
                if let ShellEffect::AskControlPeer { question, .. } = effect {
                    return question;
                }
            }
            assert!(Instant::now() < deadline, "no question");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn file(&self) -> &Path {
        self.dir.path()
    }
}

fn set_control(app: &AppCoordinator, on: bool) {
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", on),
        from_sync: false,
    })
    .expect("settings");
    for _ in 0..8 {
        app.pump();
    }
}

struct Client {
    writer: UnixStream,
    lines: Receiver<Option<Value>>,
}

impl Client {
    fn open(rig: &Rig) -> Self {
        let stream =
            UnixStream::connect(rig.dir.path().join("ArdiaControl.sock")).expect("connect");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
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
        Self { writer, lines }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.writer, "{line}").expect("write");
    }

    fn queue_request(&mut self, rig: &Rig, line: &str) {
        let before = rig.app.queued_jobs();
        self.send(line);
        assert!(
            poll_until(|| rig.app.queued_jobs() > before),
            "request never queued"
        );
    }

    fn next(&self, rig: &Rig) -> Option<Value> {
        rig.reply(&self.lines)
    }
}

fn approve_always(rig: &Rig) -> Client {
    let mut client = Client::open(rig);
    client.send(r#"{"id":1,"method":"status"}"#);
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(2)));
    assert!(client.next(rig).expect("a reply")["result"].is_object());
    client
}

fn refused_with(reply: Option<Value>, outcome: Outcome) {
    let reply = reply.expect("a refusal line");
    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], "refused");
    assert_eq!(reply["error"]["message"], refusal(outcome));
}

fn now_seconds() -> f64 {
    ardia_state::store::now_ms() as f64 / 1000.0
}

#[test]
fn an_unknown_program_waits_for_the_question_and_is_refused_when_nobody_sees_it() {
    let rig = Rig::new(Policy::default());
    let got = rig.ask_status();
    let question = rig.question();
    assert_eq!(question.name, "agent");
    assert!(question.remember);
    assert!(got.try_recv().is_err());
    rig.app
        .answer_control_peer(question.ask, PromptResult::Unshown);
    refused_with(rig.reply(&got), Outcome::Unshown);
}

#[test]
fn always_allow_saves_the_program_and_lets_it_straight_back_in() {
    let rig = Rig::new(Policy::default());
    let got = rig.ask_status();
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(2)));
    let reply = rig.reply(&got).expect("a reply");
    assert!(reply["result"]["version"].is_string());
    let saved = load(rig.file(), now_seconds()).entries;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].key, "code:c0ffee:/usr/local/bin/agent");
    assert_eq!(saved[0].until, None);
    assert_eq!(saved[0].signed_by, "Not signed by an identified developer");
    let again = rig.ask_status();
    assert!(rig.reply(&again).expect("a reply")["result"].is_object());
    assert!(
        !rig.app
            .take_effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::AskControlPeer { .. }))
    );
}

#[test]
fn half_hour_approvals_expire_and_ask_again() {
    let rig = Rig::new(Policy::default());
    let got = rig.ask_status();
    let question = rig.question();
    let before = now_seconds();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(1)));
    assert!(rig.reply(&got).expect("a reply")["result"].is_object());
    let saved = load(rig.file(), now_seconds()).entries;
    let until = saved[0].until.expect("an expiry");
    assert!(until >= before + 1800.0 - 1.0 && until <= now_seconds() + 1800.0 + 1.0);
    let mut stale = saved[0].clone();
    stale.until = Some(now_seconds() - 1.0);
    let stale = serde_json::to_vec(&[stale]).expect("json");
    std::fs::write(rig.file().join(FILE_NAME), stale).expect("write");
    let got = rig.ask_status();
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Unshown);
    refused_with(rig.reply(&got), Outcome::Unshown);
}

#[test]
fn dont_allow_refuses_and_stays_quiet_for_the_next_try() {
    let rig = Rig::new(Policy::default());
    let got = rig.ask_status();
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(3)));
    refused_with(rig.reply(&got), Outcome::Deny);
    let again = rig.ask_status();
    refused_with(rig.reply(&again), Outcome::Quiet);
    assert!(load(rig.file(), now_seconds()).entries.is_empty());
}

#[test]
fn test_instances_let_every_program_of_yours_in_without_asking() {
    let rig = Rig::new(Policy {
        same_user_is_enough: true,
        ..Policy::default()
    });
    let got = rig.ask_status();
    assert!(rig.reply(&got).expect("a reply")["result"].is_object());
    assert!(
        !rig.app
            .take_effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::AskControlPeer { .. }))
    );
}

fn program(signer: Signer, path: &str, identifier: &str) -> ControlPeer {
    ControlPeer {
        path: Some(path.into()),
        identifier: Some(identifier.into()),
        signer,
        ..agent()
    }
}

fn allow_once(rig: &Rig, question: &Question) {
    let once = question
        .choices()
        .iter()
        .position(|(_, outcome)| *outcome == Outcome::Once)
        .expect("Allow Once");
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(once)));
}

#[test]
fn a_relay_or_code_host_can_only_be_let_in_once_and_asks_again_next_time() {
    let mut rows = Vec::new();
    let mut rememberable = Vec::new();
    for peer in [
        program(Signer::Other, "/bin/nc.openbsd", "nc.openbsd"),
        program(Signer::Other, "/usr/bin/socat", "socat"),
        program(Signer::Other, "/usr/sbin/sshd", "sshd"),
        program(
            Signer::Other,
            "/usr/lib/systemd/systemd-socket-proxyd",
            "systemd-socket-proxyd",
        ),
        program(Signer::Other, "/usr/bin/gdb", "gdb"),
        program(Signer::Other, "/opt/app/electron", "electron"),
        program(Signer::Other, "/usr/bin/toybox", "toybox"),
        program(Signer::Other, "/usr/local/bin/box64", "box64"),
        program(Signer::Apple, "/usr/bin/ssh", "com.apple.ssh"),
        program(Signer::Apple, "/usr/bin/nc", "com.apple.nc"),
        program(Signer::Apple, "/Users/a/bin/agent", "com.apple.socat"),
    ] {
        let shown = format!(
            "{} ({})",
            peer.path.as_deref().unwrap_or_default(),
            peer.identifier.as_deref().unwrap_or_default()
        );
        let rig = Rig::with_peer(Policy::default(), peer);
        let got = rig.ask_status();
        let question = rig.question();
        let offered = question.titles();
        allow_once(&rig, &question);
        assert!(
            rig.reply(&got).expect("a reply")["result"].is_object(),
            "{shown}"
        );
        let saved = load(rig.file(), now_seconds()).entries.len();
        let again = rig.ask_status();
        let asked_again = rig.question();
        rig.app
            .answer_control_peer(asked_again.ask, PromptResult::Unshown);
        refused_with(rig.reply(&again), Outcome::Unshown);
        let once_only = !question.remember
            && !asked_again.remember
            && offered == ["Allow Once", "Don't Allow"]
            && saved == 0;
        rows.push(format!(
            "{} {shown}: offered {offered:?}, saved {saved}",
            if once_only { "ok  " } else { "FAIL" }
        ));
        if !once_only {
            rememberable.push(shown);
        }
    }
    println!("{}", rows.join("\n"));
    assert!(
        rememberable.is_empty(),
        "these could be remembered: {rememberable:?}"
    );
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    struct RealPeers;

    impl PeerSource for RealPeers {
        fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
            let token = ardia_app::control_peer::peer_token(fd)?;
            Some((ardia_app::control_peer::resolve(&token), token))
        }

        fn alive(&self, token: &PeerToken) -> bool {
            ardia_app::control_peer::alive(token)
        }
    }

    #[test]
    fn macos_nc_reaching_the_socket_is_named_by_its_signature_and_only_ever_let_in_once() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let rig = Rig::new(Policy::default());
        rig.app.set_control_peers(Arc::new(RealPeers));
        let mut nc = Command::new("/usr/bin/nc")
            .arg("-U")
            .arg(rig.dir.path().join("ArdiaControl.sock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("nc");
        let mut stdin = nc.stdin.take().expect("stdin");
        writeln!(stdin, r#"{{"id":1,"method":"status"}}"#).expect("write");
        let question = rig.question();
        println!(
            "real /usr/bin/nc -U: name {}, identifier {}, {}, offered {:?}",
            question.name,
            question.identifier,
            question.signed_by,
            question.titles()
        );
        assert_eq!(question.name, "nc");
        assert_eq!(question.identifier, "com.apple.nc");
        assert_eq!(question.signed_by, "Part of macOS, signed by Apple");
        assert!(!question.remember);
        allow_once(&rig, &question);
        let mut stdout = nc.stdout.take().expect("stdout");
        let (send, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while stdout.read(&mut byte).unwrap_or(0) == 1 && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            let _ = send.send(serde_json::from_slice::<Value>(&line).ok());
        });
        let reply = rig.reply(&got).expect("a reply");
        drop(stdin);
        let _ = nc.kill();
        let _ = nc.wait();
        assert!(reply["result"].is_object(), "{reply}");
        assert!(load(rig.file(), now_seconds()).entries.is_empty());
    }

    #[test]
    fn ardia_itself_gets_in_through_the_real_peer_check() {
        let rig = Rig::new(Policy::for_launch(false, None));
        rig.app.set_control_peers(Arc::new(SystemPeerProbe));
        let got = rig.ask_status();
        assert!(rig.reply(&got).expect("a reply")["result"].is_object());
    }

    struct SystemPeerProbe;

    impl PeerSource for SystemPeerProbe {
        fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
            let token = ardia_app::control_peer::peer_token(fd)?;
            let peer = ardia_app::control_peer::resolve(&token);
            assert_eq!(token.pid(), std::process::id() as i32);
            assert!(
                peer.cdhash.is_some(),
                "the test binary is identified by its code hash"
            );
            Some((peer, token))
        }

        fn alive(&self, token: &PeerToken) -> bool {
            ardia_app::control_peer::alive(token)
        }
    }
}

#[test]
fn turning_control_off_closes_programs_and_refuses_new_ones() {
    let rig = Rig::new(Policy::default());
    let client = approve_always(&rig);
    set_control(&rig.app, false);
    assert_eq!(client.next(&rig), None, "the open connection was closed");
    let got = rig.ask_status();
    let reply = rig.reply(&got).expect("a refusal line");
    assert_eq!(reply["error"]["code"], "failed");
    assert_eq!(reply["error"]["message"], "Control is off.");
    assert!(
        !rig.app
            .take_effects()
            .iter()
            .any(|e| matches!(e, ShellEffect::AskControlPeer { .. })),
        "nobody is asked while control is off"
    );
}

#[test]
fn a_second_launch_hands_links_over_while_control_is_off() {
    let rig = Rig::new(Policy {
        same_user_is_enough: true,
        ..Policy::default()
    });
    set_control(&rig.app, false);
    let mut client = Client::open(&rig);
    client.send(r#"{"id":1,"method":"status"}"#);
    let status = client.next(&rig).expect("a reply");
    assert_eq!(status["error"]["message"], "Control is off.");
    client.send(r#"{"id":2,"method":"open_url","params":{"url":"https://handoff.example/"}}"#);
    assert_eq!(
        client.next(&rig).expect("a reply")["result"]["opened"],
        true
    );
    client.send(r#"{"id":3,"method":"list_tabs"}"#);
    assert_eq!(
        client.next(&rig).expect("a reply")["error"]["message"],
        "Control is off."
    );
}

#[test]
fn a_request_queued_before_a_revoke_does_not_run() {
    let rig = Rig::new(Policy::default());
    let mut client = approve_always(&rig);
    let tabs = rig.app.store().snapshot().tabs.len();
    client.queue_request(
        &rig,
        r#"{"id":2,"method":"new_tab","params":{"url":"https://queued.example/"}}"#,
    );
    let key = load(rig.file(), now_seconds()).entries[0].key.clone();
    let mut revoking = rig.app.settings_call(SettingsCall::RevokeApproval(key));
    assert!(
        poll_until(|| {
            rig.app.poll_parked();
            let Some(result) = revoking.try_recv().expect("revoke reply") else {
                return false;
            };
            assert_eq!(result.expect("revoke")["removed"], true);
            true
        }),
        "the approval was never revoked"
    );
    assert_eq!(
        client.next(&rig),
        None,
        "no answer reaches the revoked program"
    );
    for _ in 0..8 {
        rig.app.pump();
    }
    assert_eq!(
        rig.app.store().snapshot().tabs.len(),
        tabs,
        "the queued request didn't open a tab"
    );
}

#[test]
fn a_timed_approval_that_ends_while_a_request_waits_for_the_main_thread_does_not_run_it() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new(Policy::default());
    let expires = now_seconds() + 1.5;
    let approval = serde_json::json!([{
        "key": "code:c0ffee:/usr/local/bin/agent",
        "name": "agent",
        "signedBy": "Not signed by an identified developer",
        "added": now_seconds(),
        "until": expires,
    }]);
    let path = rig.file().join(FILE_NAME);
    std::fs::write(&path, approval.to_string()).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
    let tabs = rig.app.store().snapshot().tabs.len();
    let mut client = Client::open(&rig);
    client.queue_request(
        &rig,
        r#"{"id":1,"method":"new_tab","params":{"url":"https://late.example/"}}"#,
    );
    assert!(
        poll_until(|| now_seconds() >= expires),
        "approval never expired"
    );
    assert_eq!(
        client.next(&rig),
        None,
        "no answer reaches the expired program"
    );
    for _ in 0..8 {
        rig.app.pump();
    }
    assert_eq!(
        rig.app.store().snapshot().tabs.len(),
        tabs,
        "the request queued before the approval ended didn't open a tab"
    );
}

type Seen = Arc<parking_lot::Mutex<Vec<Value>>>;

const PROGRAM_TOKEN: &str = "program-token-0123456789abcdefghijklmnop";
const SERVER_TOKEN: &str = "server-token-0123456789abcdefghijklmnopq";

fn token_engine(rig: &Rig) -> (Seen, Seen) {
    let asked: Seen = Arc::default();
    let revoked: Seen = Arc::default();
    let asks = asked.clone();
    rig.engine
        .set_service_handler("ac_cli_devtools_endpoint", move |_, args| {
            asks.lock().push(args.clone());
            let mut reply = serde_json::json!({ "state": "on", "port": 9333, "generation": 3 });
            if let Some(grant) = args.get("grant").and_then(Value::as_str) {
                reply["token"] = Value::from(PROGRAM_TOKEN);
                reply["grant"] = Value::from(grant);
            } else {
                reply["token"] = Value::from(SERVER_TOKEN);
            }
            Ok(reply)
        });
    let revokes = revoked.clone();
    rig.engine
        .set_service_handler("ac_cli_token_revoke", move |_, args| {
            revokes.lock().push(args.clone());
            Ok(serde_json::json!({ "revoked": true, "closed": 1 }))
        });
    (asked, revoked)
}

fn wait_for(rig: &Rig, seen: &Seen, what: &str) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rig.app.pump();
        let now = seen.lock().clone();
        if !now.is_empty() {
            return now;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ask_for_token(rig: &Rig, client: &mut Client) -> Value {
    client.send(r#"{"id":9,"method":"control.devtoolsEndpoint"}"#);
    client.next(rig).expect("a reply")
}

#[test]
fn an_approved_program_gets_a_token_of_its_own_that_ends_with_its_approval() {
    let rig = Rig::new(Policy::default());
    let (asked, revoked) = token_engine(&rig);
    let mut client = approve_always(&rig);
    let reply = ask_for_token(&rig, &mut client);
    assert_eq!(reply["result"]["token"], PROGRAM_TOKEN);
    let key = load(rig.file(), now_seconds()).entries[0].key.clone();
    let grant = asked.lock()[0]["grant"]
        .as_str()
        .expect("a per-connection grant")
        .to_owned();
    assert!(grant.starts_with('c'));
    assert_eq!(
        asked.lock().as_slice(),
        &[serde_json::json!({ "grant": grant, "until": null })],
        "the engine is asked for a per-connection token, never the server's"
    );
    let _revoking = rig.app.settings_call(SettingsCall::RevokeApproval(key));
    let revokes = wait_for(&rig, &revoked, "removing the approval takes its token back");
    assert_eq!(revokes, vec![serde_json::json!({ "grant": grant })]);
}

#[test]
fn disconnecting_an_approved_connection_or_turning_control_off_revokes_its_token() {
    let rig = Rig::new(Policy::default());
    let (asked, revoked) = token_engine(&rig);
    let mut client = approve_always(&rig);
    assert_eq!(
        ask_for_token(&rig, &mut client)["result"]["token"],
        PROGRAM_TOKEN
    );
    let grant = asked.lock()[0]["grant"].as_str().expect("grant").to_owned();
    let _ = client.writer.shutdown(std::net::Shutdown::Both);
    drop(client);
    let revokes = wait_for(
        &rig,
        &revoked,
        "closing an approved connection takes its token back",
    );
    assert_eq!(revokes, vec![serde_json::json!({ "grant": grant })]);

    revoked.lock().clear();
    let mut second = Client::open(&rig);
    assert_eq!(
        ask_for_token(&rig, &mut second)["result"]["token"],
        PROGRAM_TOKEN
    );
    let second_grant = asked.lock()[1]["grant"].as_str().expect("grant").to_owned();
    rig.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", false),
            from_sync: false,
        })
        .expect("control off");
    let off_revokes = wait_for(
        &rig,
        &revoked,
        "turning control off revokes every live DevTools token",
    );
    assert_eq!(
        off_revokes,
        vec![serde_json::json!({ "grant": second_grant })]
    );
}

#[test]
fn a_half_hour_approval_hands_its_deadline_to_the_engine() {
    let rig = Rig::new(Policy::default());
    let (asked, _) = token_engine(&rig);
    let mut client = Client::open(&rig);
    client.send(r#"{"id":1,"method":"status"}"#);
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(1)));
    assert!(client.next(&rig).expect("a reply")["result"].is_object());
    assert_eq!(
        ask_for_token(&rig, &mut client)["result"]["token"],
        PROGRAM_TOKEN
    );
    let saved = load(rig.file(), now_seconds()).entries;
    let args = asked.lock()[0].clone();
    assert!(args["grant"].as_str().is_some_and(|g| g.starts_with('c')));
    assert_eq!(args["until"].as_f64(), saved[0].until);
}

#[test]
fn an_engine_that_ignores_grant_is_refused_for_a_program() {
    let rig = Rig::new(Policy::default());
    rig.engine
        .set_service_handler("ac_cli_devtools_endpoint", move |_, _| {
            Ok(serde_json::json!({ "state": "on", "port": 9333, "generation": 3, "token": SERVER_TOKEN }))
        });
    let mut client = approve_always(&rig);
    let reply = ask_for_token(&rig, &mut client);
    assert_eq!(reply["error"]["code"], "failed");
    assert_eq!(
        reply["error"]["message"],
        "Ardia couldn't read the DevTools token."
    );
}

#[test]
fn an_allow_once_token_ends_when_its_connection_does() {
    let rig = Rig::new(Policy::default());
    let (asked, revoked) = token_engine(&rig);
    let mut client = Client::open(&rig);
    client.send(r#"{"id":1,"method":"status"}"#);
    let question = rig.question();
    rig.app
        .answer_control_peer(question.ask, PromptResult::Chose(Some(0)));
    assert!(client.next(&rig).expect("a reply")["result"].is_object());
    assert_eq!(
        ask_for_token(&rig, &mut client)["result"]["token"],
        PROGRAM_TOKEN
    );
    let grant = asked.lock()[0]["grant"]
        .as_str()
        .expect("a grant")
        .to_owned();
    assert!(
        grant.starts_with('c'),
        "Allow Once binds the token to the connection"
    );
    assert!(revoked.lock().is_empty());
    let _ = client.writer.shutdown(std::net::Shutdown::Both);
    drop(client);
    let revokes = wait_for(
        &rig,
        &revoked,
        "closing the connection takes its token back",
    );
    assert_eq!(revokes, vec![serde_json::json!({ "grant": grant })]);
}

#[test]
fn an_approved_program_never_falls_back_to_the_servers_token() {
    let rig = Rig::new(Policy::default());
    let mut client = approve_always(&rig);
    let before = rig.engine.calls().len();
    let reply = ask_for_token(&rig, &mut client);
    assert_eq!(reply["error"]["code"], "failed");
    assert_eq!(
        reply["error"]["message"],
        "Ardia couldn't read the DevTools token."
    );
    assert!(
        !rig.engine.calls()[before..].iter().any(|call| matches!(
            call,
            ardia_engine::mock::MockCall::Service { name, .. } if name == "ac_cli_control"
        )),
        "an engine without per-approval tokens never hands a program the shared one"
    );
}

#[test]
fn ardia_itself_still_gets_the_servers_token() {
    let rig = Rig::new(Policy {
        same_user_is_enough: true,
        ..Policy::default()
    });
    let (asked, _) = token_engine(&rig);
    let mut client = Client::open(&rig);
    assert_eq!(
        ask_for_token(&rig, &mut client)["result"]["token"],
        SERVER_TOKEN
    );
    assert_eq!(asked.lock().as_slice(), &[serde_json::json!({})]);
}
