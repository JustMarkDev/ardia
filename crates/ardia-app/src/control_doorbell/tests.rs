#[cfg(unix)]
use std::os::unix::net::UnixStream as Stream;

use super::*;
use crate::control_peer::Signer;

#[test]
#[cfg(unix)]
fn a_closed_write_half_has_left_but_only_a_full_close_has_hung_up() {
    let (ours, theirs) = Stream::pair().expect("a socket pair");
    assert!(!peer_left(&ours) && !peer_hung_up(&ours));
    theirs
        .shutdown(std::net::Shutdown::Write)
        .expect("shut the write half");
    assert!(peer_left(&ours), "the request is all in");
    assert!(!peer_hung_up(&ours), "it still waits for the answer");
    drop(theirs);
    assert!(peer_left(&ours));
    assert!(
        hung_up_once_inherited_copies_close(&ours),
        "nobody is left to answer"
    );
}

#[cfg(unix)]
fn hung_up_once_inherited_copies_close(ours: &Stream) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !peer_hung_up(ours) {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

#[test]
fn only_a_full_windows_pipe_reports_busy() {
    let full = if cfg!(windows) { "busy" } else { "refused" };
    assert_eq!(refusal_line(Outcome::Full)["error"]["code"], full);
    assert_eq!(refusal_line(Outcome::Quiet)["error"]["code"], "refused");
    assert_eq!(refusal_line(Outcome::Off)["error"]["code"], "failed");
}

fn peer(identifier: &str) -> ControlPeer {
    ControlPeer {
        pid: 7,
        path: Some(format!("/opt/{identifier}")),
        identifier: Some(identifier.into()),
        signer: Signer::Team("T1".into()),
        developer: Some("Dev".into()),
        cdhash: Some("ff".into()),
        hardened: false,
        bundle_name: None,
    }
}

fn token(pid: u32) -> PeerToken {
    PeerToken([0, 0, 0, 0, 0, pid, 0, 1])
}

fn asked(ring: Ring) -> Question {
    match ring {
        Ring::Asked(question) => question,
        other => panic!("expected an ask, got {other:?}"),
    }
}

#[test]
fn the_prompt_copy_matches_the_old_doorbell() {
    let mut bell = Doorbell::default();
    let p = peer("com.example.agent");
    let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
    assert_eq!(TITLE, "A program wants to control Ardia");
    assert_eq!(
        q.message(),
        "“com.example.agent”: Signed by Dev (T1)\n/opt/com.example.agent\n\nIt could open, read and change your tabs and pages, with your logins, as the ardia command can."
    );
    assert_eq!(
        q.titles(),
        vec![
            "Allow Once",
            "Allow for 30 Minutes",
            "Always Allow",
            "Don't Allow"
        ]
    );
    assert_eq!(q.cancel_choice(), 3);
    assert_eq!(q.deadline, ASK_SECONDS);
    let anon = ControlPeer::unknown(9);
    let q = asked(bell.ring(2, &anon, None, token(9), 0.0));
    assert!(!q.remember);
    assert_eq!(q.titles(), vec!["Allow Once", "Don't Allow"]);
    assert_eq!(
        q.message(),
        format!(
            "“An unknown program”: Not signed by an identified developer\n\n{WHAT_IT_CAN_DO}\n\n{ONLY_ONCE}"
        )
    );
    assert_eq!(
        q.answer_for(PromptResult::Chose(Some(1))),
        Some(Outcome::Deny)
    );
    assert_eq!(q.answer_for(PromptResult::Chose(None)), None);
    assert_eq!(q.answer_for(PromptResult::Chose(Some(5))), None);
    assert_eq!(q.answer_for(PromptResult::Unshown), Some(Outcome::Unshown));
    assert_eq!(prompt_text("a\u{2028}b", 5), "ab");
}

#[test]
fn allowing_saves_with_the_old_expiry_and_admits_every_waiter() {
    let mut bell = Doorbell::default();
    let p = peer("agent");
    let key = p.approval_key();
    let q = asked(bell.ring(1, &p, key.clone(), token(7), 100.0));
    assert_eq!(
        bell.ring(2, &p, key.clone(), token(7), 101.0),
        Ring::Joined(q.ask)
    );
    let other_process = asked(bell.ring(3, &p, key, token(8), 101.0));
    let mut saved = None;
    let (ok, ended) = bell.answer(
        q.ask,
        Outcome::HalfHour,
        110.0,
        |_| true,
        |a| {
            saved = Some(a);
            true
        },
    );
    assert!(ok);
    let saved = saved.expect("saved");
    assert_eq!(saved.until, Some(110.0 + HALF_HOUR_SECONDS));
    assert_eq!(saved.added, 110.0);
    assert_eq!(ended.len(), 2);
    assert_eq!(ended[0].connections, vec![1, 2]);
    assert!(
        ended
            .iter()
            .all(|e| e.admit && e.outcome == Outcome::HalfHour)
    );
    assert_eq!(ended[1].ask, other_process.ask);
    assert_eq!(ended[0].grant.until, Some(110.0 + HALF_HOUR_SECONDS));
    assert_eq!(bell.waiting_count(), 0);
}

#[test]
fn always_has_no_expiry_and_unsaved_still_admits_once() {
    let mut bell = Doorbell::default();
    let p = peer("agent");
    let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
    let (_, ended) = bell.answer(q.ask, Outcome::Always, 1.0, |_| true, |a| a.until.is_none());
    assert_eq!(ended[0].grant.until, None);
    assert_eq!(ended[0].outcome, Outcome::Always);
    let q = asked(bell.ring(2, &p, p.approval_key(), token(7), 2.0));
    let (_, ended) = bell.answer(q.ask, Outcome::Always, 3.0, |_| true, |_| false);
    assert_eq!(ended[0].outcome, Outcome::Unsaved);
    assert!(ended[0].admit);
    assert_eq!(ended[0].grant, Grant::default());
}

#[test]
fn denying_refuses_and_keeps_the_program_quiet_for_30_seconds() {
    let mut bell = Doorbell::default();
    let p = peer("agent");
    let key = p.approval_key();
    let q = asked(bell.ring(1, &p, key.clone(), token(7), 0.0));
    let twin = asked(bell.ring(2, &p, key.clone(), token(8), 0.0));
    let (ok, ended) = bell.answer(q.ask, Outcome::Deny, 5.0, |_| true, |_| true);
    assert!(ok);
    assert_eq!(ended.len(), 2);
    assert!(ended.iter().all(|e| !e.admit && e.outcome == Outcome::Deny));
    assert_eq!(ended[1].ask, twin.ask);
    assert_eq!(
        bell.ring(3, &p, key.clone(), token(7), 34.0),
        Ring::Refused(Outcome::Quiet)
    );
    assert!(matches!(
        bell.ring(4, &p, key, token(7), 35.0),
        Ring::Asked(_)
    ));
    assert_eq!(
        refusal(Outcome::Quiet),
        "You chose Don't Allow when Ardia asked whether this program may control it."
    );
}

#[test]
fn asks_time_out_after_a_minute_and_end_when_the_program_leaves() {
    let mut bell = Doorbell::default();
    let p = peer("agent");
    let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
    assert!(bell.check(59.0, |_| true).is_empty());
    let ended = bell.check(60.0, |_| true);
    assert_eq!(ended[0].outcome, Outcome::Timeout);
    assert_eq!(ended[0].connections, vec![1]);
    assert_eq!(
        bell.ring(2, &p, p.approval_key(), token(7), 61.0),
        Ring::Refused(Outcome::Quiet)
    );
    let (ok, _) = bell.answer(q.ask, Outcome::Once, 61.0, |_| true, |_| true);
    assert!(!ok);
    let anon = ControlPeer::unknown(1);
    let q = asked(bell.ring(3, &anon, None, token(1), 0.0));
    bell.leave(3);
    let (ok, ended) = bell.answer(q.ask, Outcome::Once, 1.0, |_| true, |_| true);
    assert!(!ok);
    assert_eq!(ended[0].outcome, Outcome::Left);
    let q = asked(bell.ring(4, &anon, None, token(1), 0.0));
    let ended = bell.check(1.0, |_| false);
    assert_eq!(ended[0].ask, q.ask);
    assert_eq!(ended[0].outcome, Outcome::Left);
}

#[test]
fn at_most_eight_programs_wait_and_stop_refuses_them_all() {
    let mut bell = Doorbell::default();
    for n in 0..MAX_WAITING as u64 {
        let p = peer(&format!("agent{n}"));
        assert!(matches!(
            bell.ring(n, &p, p.approval_key(), token(n as u32), 0.0),
            Ring::Asked(_)
        ));
    }
    let p = peer("late");
    assert_eq!(
        bell.ring(99, &p, p.approval_key(), token(99), 0.0),
        Ring::Refused(Outcome::Full)
    );
    let ended = bell.stop();
    assert_eq!(ended.len(), MAX_WAITING);
    assert!(ended.iter().all(|e| e.outcome == Outcome::Stopped));
    assert_eq!(
        refusal(Outcome::Unshown),
        "Ardia has to ask before this program may control it, and nobody can see the question (no Ardia window is on screen, or Ardia runs in the background)."
    );
}

#[test]
fn an_ask_stopped_by_turning_control_off_counts_under_the_consent_of_that_write() {
    let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
        telemetry: true,
        ..crate::race_lab::LabOptions::default()
    });
    lab.sharing(false);
    let written_under = crate::counted::token();
    let gate = lab.app.control_gate();
    let a = peer("a");
    let _ = asked(gate.state.lock().doorbell.ring(
        1,
        &a,
        a.approval_key(),
        token(1),
        now_seconds(),
    ));
    lab.sharing(true);
    let field = doorbell_outcome_field(Outcome::Stopped).expect("stops are counted");
    let stopped = || {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let _ = stopped();
    let engine = lab.app.engine().expect("an engine");
    lab.app.send_control(
        &engine,
        crate::program_control::ControlSend {
            args: serde_json::json!({ "on": false }),
            request: 1,
            on: false,
            consent: written_under,
        },
    );
    assert!(gate.state.lock().doorbell.open_asks().is_empty());
    assert_eq!(stopped(), 0, "control was turned off while sharing was off");
}

#[test]
fn an_ask_another_app_stops_at_the_same_time_never_counts_in_a_labs_period() {
    let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
        telemetry: true,
        ..crate::race_lab::LabOptions::default()
    });
    let field = doorbell_outcome_field(Outcome::Stopped).expect("stops are counted");
    let period = ardia_telemetry::consent_now();
    assert!(period.is_some());
    let _ = ardia_telemetry::counts::take(period.as_ref());
    std::thread::spawn(|| {
        let (app, gate) = settling_rig();
        let a = peer("a");
        let _ = asked(gate.state.lock().doorbell.ring(
            1,
            &a,
            a.approval_key(),
            token(1),
            now_seconds(),
        ));
        app.retire_control_programs();
        assert!(gate.state.lock().doorbell.open_asks().is_empty());
    })
    .join()
    .expect("the other app");
    let counts = ardia_telemetry::counts::take(period.as_ref());
    assert_eq!(counts.get(field), None);
    drop(lab);
}

#[test]
fn an_ask_that_times_out_is_counted_under_the_consent_it_was_asked_under() {
    let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
        telemetry: true,
        ..crate::race_lab::LabOptions::default()
    });
    lab.sharing(false);
    let mut bell = Doorbell::default();
    let a = peer("a");
    let _ = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
    lab.sharing(true);
    let field = doorbell_outcome_field(Outcome::Timeout).expect("timeouts are counted");
    let timeouts = || {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let _ = timeouts();
    let ended = bell.check(ASK_SECONDS + 1.0, |_| true);
    assert_eq!(ended.len(), 1);
    lab.app.deliver(&lab.app.control_gate(), ended);
    assert_eq!(timeouts(), 0, "the ask began while sharing was off");
}

#[test]
fn a_queued_question_is_counted_shown_under_the_consent_it_was_asked_under() {
    let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
        telemetry: true,
        ..crate::race_lab::LabOptions::default()
    });
    lab.sharing(false);
    let mut bell = Doorbell::default();
    let a = peer("a");
    let b = peer("b");
    let qa = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
    let qb = Question {
        deadline: f64::MAX,
        ..asked(bell.ring(2, &b, b.approval_key(), token(2), 0.0))
    };
    let gate = lab.app.control_gate();
    assert_eq!(gate.state.lock().prompts.asked(qa.clone(), 0.0).len(), 1);
    assert!(gate.state.lock().prompts.asked(qb, 0.0).is_empty());
    lab.sharing(true);
    let shown = || {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get("cli_socket_doorbells_shown")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let _ = shown();
    lab.app
        .answer_control_peer(qa.ask, PromptResult::Chose(None));
    assert_eq!(gate.state.lock().prompts.showing(), Some(2));
    assert_eq!(
        shown(),
        0,
        "the queued question was asked while sharing was off"
    );
}

#[test]
fn the_prompt_queue_shows_one_question_at_a_time() {
    let mut bell = Doorbell::default();
    let a = peer("a");
    let b = peer("b");
    let qa = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
    let qb = asked(bell.ring(2, &b, b.approval_key(), token(2), 0.0));
    let mut queue = PromptQueue::default();
    assert_eq!(
        queue.asked(qa.clone(), 0.0),
        vec![PromptStep::Show(qa.clone())]
    );
    assert!(queue.asked(qb.clone(), 0.0).is_empty());
    assert_eq!(
        queue.answered(qa.ask, PromptResult::Chose(Some(2)), 1.0),
        vec![
            PromptStep::Answer(qa.ask, Outcome::Always),
            PromptStep::Show(qb.clone())
        ]
    );
    assert_eq!(queue.ended(qb.ask), vec![PromptStep::Dismiss(qb.ask)]);
    assert!(queue.ended(qb.ask).is_empty());
    assert!(
        queue
            .answered(qb.ask, PromptResult::Chose(None), 2.0)
            .is_empty()
    );
    let late = Question {
        deadline: 5.0,
        ..qa.clone()
    };
    assert!(queue.asked(late, 6.0).is_empty());
    assert_eq!(queue.showing(), None);
    assert!(queue.asked(qa.clone(), 0.0).len() == 1);
    assert!(queue.asked(qb.clone(), 0.0).is_empty());
    assert!(queue.ended(qb.ask).is_empty());
    assert_eq!(
        queue.answered(qa.ask, PromptResult::Unshown, 1.0),
        vec![PromptStep::Answer(qa.ask, Outcome::Unshown)]
    );
}

#[test]
fn the_15_second_recheck_sees_timed_and_expired_approvals() {
    let wire = serde_json::json!({ "approvals": [
        { "key": "a", "until": 5_000.0 },
        { "key": "b" }
    ] });
    assert!(timed_approvals(&wire));
    assert!(!expired_approvals(&wire, 4_999.0));
    assert!(expired_approvals(&wire, 5_000.0));
    let forever = serde_json::json!({ "approvals": [{ "key": "b" }] });
    assert!(!timed_approvals(&forever));
    assert!(!timed_approvals(&serde_json::json!({})));
    assert_eq!(APPROVALS_RECHECK, Duration::from_secs(15));
}

struct AlivePeers;

impl PeerSource for AlivePeers {
    #[cfg(unix)]
    fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        None
    }

    fn alive(&self, _: &PeerToken) -> bool {
        true
    }
}

#[test]
fn saving_an_approval_leaves_the_gate_free_for_main_thread_checks() {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("s13"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let gate = app.control_gate();
    *gate.peers.lock() = Arc::new(AlivePeers);
    let p = peer("agent");
    let q = asked(gate.state.lock().doorbell.ring(
        1,
        &p,
        p.approval_key(),
        token(7),
        now_seconds(),
    ));
    let mut free = None;
    app.settle_with(
        q.ask,
        Outcome::Always,
        |_| {
            free = Some(gate.state.try_lock().is_some());
            Some(Vec::new())
        },
        |_| {},
    );
    assert_eq!(
        free,
        Some(true),
        "the approval is saved without the gate held"
    );
    assert!(gate.state.lock().doorbell.open_asks().is_empty());
}

fn settling_rig() -> (Arc<AppCoordinator>, Arc<ControlGate>) {
    settling_rig_in(None)
}

pub(crate) fn settling_rig_in(
    data_dir: Option<std::path::PathBuf>,
) -> (Arc<AppCoordinator>, Arc<ControlGate>) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("s24"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let config = crate::CoordinatorConfig {
        data_dir,
        ..crate::CoordinatorConfig::default()
    };
    let app = AppCoordinator::new(store, engine, config);
    let gate = app.control_gate();
    *gate.peers.lock() = Arc::new(AlivePeers);
    (app, gate)
}

type AskEnding = fn(&AppCoordinator, &ControlGate);

#[test]
fn an_ask_that_ends_while_its_approval_saves_leaves_no_approval_behind() {
    let endings: [(&str, AskEnding); 3] = [
        ("timed out", |_, gate| {
            let ended = gate
                .state
                .lock()
                .doorbell
                .check(now_seconds() + ASK_SECONDS + 1.0, |_| true);
            assert_eq!(ended.len(), 1);
        }),
        ("left", |_, gate| gate.state.lock().doorbell.leave(1)),
        ("stopped", |app, _| app.retire_control_programs()),
    ];
    for (how, end) in endings {
        let (app, gate) = settling_rig();
        let p = peer("agent");
        let q = asked(gate.state.lock().doorbell.ring(
            1,
            &p,
            p.approval_key(),
            token(7),
            now_seconds(),
        ));
        let file: Mutex<Vec<StoredApproval>> = Mutex::new(Vec::new());
        app.settle_with(
            q.ask,
            Outcome::Always,
            |approval| {
                file.lock().push(approval);
                end(&app, &gate);
                Some(Vec::new())
            },
            |approval| file.lock().retain(|kept| kept.key != approval.key),
        );
        assert!(
            file.lock().is_empty(),
            "an ask that {how} while saving keeps no approval"
        );
        assert!(gate.state.lock().doorbell.open_asks().is_empty());
    }
    let (app, gate) = settling_rig();
    let p = peer("agent");
    let q = asked(gate.state.lock().doorbell.ring(
        1,
        &p,
        p.approval_key(),
        token(7),
        now_seconds(),
    ));
    let file: Mutex<Vec<StoredApproval>> = Mutex::new(Vec::new());
    app.settle_with(
        q.ask,
        Outcome::Always,
        |approval| {
            file.lock().push(approval);
            Some(Vec::new())
        },
        |approval| file.lock().retain(|kept| kept.key != approval.key),
    );
    assert_eq!(file.lock().len(), 1, "an answered ask keeps its approval");
}

#[cfg(any(unix, windows))]
fn live_with(gate: &ControlGate, connection: u64, key: &str, until: f64) -> PeerHandle {
    let (peer, other) = PeerHandle::pair();
    let grant = Grant {
        key: Some(key.to_owned()),
        until: Some(until),
        ..Grant::default()
    };
    gate.state
        .lock()
        .live
        .insert(connection, LiveConnection::new(grant, peer));
    other
}

#[cfg(any(unix, windows))]
#[test]
fn an_expired_connection_is_judged_from_memory_and_a_new_approval_renews_it() {
    let dir = tempfile::tempdir().expect("a data folder");
    let (app, gate) = settling_rig_in(Some(dir.path().to_owned()));
    let p = peer("agent");
    let key = p.approval_key().expect("a key");
    let now = now_seconds();
    assert!(crate::control_approvals::add(dir.path(), p.approval(&key, now, None), now).is_some());
    let _expired = live_with(&gate, 5, &key, now - 1.0);
    assert!(
        !app.control_connection_live(5),
        "a grant that ran out ends without the approvals file being read"
    );
    let (app, gate) = settling_rig();
    let _waiting = live_with(&gate, 6, &key, now_seconds() - 1.0);
    let q = asked(
        gate.state
            .lock()
            .doorbell
            .ring(1, &p, Some(key), token(7), now_seconds()),
    );
    app.settle_with(q.ask, Outcome::Always, |_| Some(Vec::new()), |_| {});
    assert!(
        app.control_connection_live(6),
        "a fresh Always reaches the program already connected under that key"
    );
}

pub(crate) fn coordinator_with_control(
    on: bool,
) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("s2"),
    ));
    let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
    app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
        from_sync: false,
    })
    .expect("settings");
    (app, engine)
}

#[cfg(any(unix, windows))]
fn program_grant() -> Grant {
    Grant {
        key: Some("agent".into()),
        ..Grant::default()
    }
}

#[test]
#[cfg(windows)]
fn windows_devtools_requires_both_engine_services_before_returning_a_grant() {
    use crate::control_methods::{DEVTOOLS_ENDPOINT_CALL, DEVTOOLS_REVOKE_CALL, UNREADABLE};
    use ardia_engine::mock::MockCall;
    use serde_json::json;

    for (issuer, revoker) in [(false, false), (true, false), (false, true), (true, true)] {
        let (app, engine) = coordinator_with_control(true);
        app.admit_same_user_peer(
            51,
            false,
            crate::ipc::socket::Pipe::from(std::os::windows::io::OwnedHandle::from(
                tempfile::tempfile().unwrap(),
            )),
        )
        .expect("a live Windows peer");
        engine.take_calls();
        if issuer {
            engine.set_service_handler(DEVTOOLS_ENDPOINT_CALL, |_, args| {
                assert_eq!(args["grant"], "c51");
                Ok(json!({
                    "grant": "c51",
                    "token": "example-token-for-c51",
                    "port": 9222,
                    "generation": 1,
                }))
            });
        }
        if revoker {
            engine.set_service_handler(DEVTOOLS_REVOKE_CALL, |_, args| {
                assert_eq!(args["grant"], token_grant_for_connection(0));
                Ok(json!({"revoked": false, "closed": 0}))
            });
        }

        let (send, receive) = std::sync::mpsc::channel();
        app.read_devtools_endpoint(51, move |answer| send.send(answer).unwrap());
        app.poll_parked();
        let answer = receive.try_recv().expect("the DevTools endpoint reply");
        if issuer && revoker {
            assert_eq!(answer.unwrap()["token"], "example-token-for-c51");
        } else {
            assert_eq!(answer.unwrap_err().message, UNREADABLE);
        }
        let calls: Vec<_> = engine
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Service { name, .. }
                    if matches!(
                        name.as_str(),
                        DEVTOOLS_REVOKE_CALL | DEVTOOLS_ENDPOINT_CALL | "ac_cli_control"
                    ) =>
                {
                    Some(name)
                }
                _ => None,
            })
            .collect();
        if revoker {
            assert_eq!(calls, [DEVTOOLS_REVOKE_CALL, DEVTOOLS_ENDPOINT_CALL]);
        } else {
            assert_eq!(calls, [DEVTOOLS_REVOKE_CALL]);
        }
    }
}

#[test]
#[cfg(windows)]
fn an_abandoned_revoker_probe_never_issues_a_devtools_grant() {
    use crate::control_methods::{DEVTOOLS_ENDPOINT_CALL, DEVTOOLS_REVOKE_CALL};
    use std::sync::atomic::{AtomicBool, Ordering};

    let (app, engine) = coordinator_with_control(true);
    let pipe = std::os::windows::io::OwnedHandle::from(tempfile::tempfile().unwrap());
    app.admit_same_user_peer(61, false, crate::ipc::socket::Pipe::from(pipe))
        .expect("a live Windows peer");
    engine.set_service_handler(DEVTOOLS_REVOKE_CALL, |_, _| {
        Ok(serde_json::json!({"revoked": false, "closed": 0}))
    });
    engine.gate().hold_services(&[DEVTOOLS_REVOKE_CALL]);
    let abandoned = Arc::new(AtomicBool::new(false));
    let ticket = crate::request_ticket::Ticket::admitted(
        app.clock(),
        Duration::from_secs(3),
        abandoned.clone(),
    );
    let (send, receive) = std::sync::mpsc::channel();
    crate::request_ticket::under(Some(ticket), || {
        app.read_devtools_endpoint(61, move |answer| send.send(answer).unwrap());
    });
    let held = engine.gate().held();
    assert_eq!(held.len(), 1);
    abandoned.store(true, Ordering::Release);
    assert!(engine.gate().release(held[0].id));
    app.poll_parked();

    assert_eq!(
        receive.try_recv().unwrap().unwrap_err().message,
        crate::control_protocol::NO_ANSWER_IN_TIME
    );
    assert!(!engine.take_calls().iter().any(|call| matches!(call,
        ardia_engine::mock::MockCall::Service { name, .. } if name == DEVTOOLS_ENDPOINT_CALL
    )));
}

#[test]
#[cfg(any(unix, windows))]
fn devtools_grants_end_when_the_peer_closes_or_control_turns_off() {
    use ardia_engine::mock::MockCall;
    use serde_json::json;

    let (app, engine) = coordinator_with_control(true);
    engine.set_service_handler(crate::control_methods::DEVTOOLS_REVOKE_CALL, |_, _| {
        Ok(json!({"revoked": true}))
    });
    let devtools_grant = |id| TokenScope::Grant {
        id: token_grant_for_connection(id),
        until: None,
    };
    let mut peers = Vec::new();
    for id in 41..=44 {
        let (peer, other) = PeerHandle::pair();
        peers.push(other);
        #[cfg(unix)]
        app.register_live(
            &app.control_gate(),
            id,
            Grant {
                instance: id == 43,
                ..Grant::default()
            },
            peer,
        )
        .expect("live peer");
        #[cfg(windows)]
        app.admit_same_user_peer(id, id == 43, peer.into_pipe())
            .expect("live peer");
    }
    assert_eq!(app.claim_control_token_scope(0), Some(TokenScope::Server));
    for id in [41, 42] {
        assert_eq!(app.claim_control_token_scope(id), Some(devtools_grant(id)));
    }
    assert!(app.control_connection_instance(43));
    let instance = if cfg!(windows) {
        devtools_grant(43)
    } else {
        TokenScope::Server
    };
    assert_eq!(app.claim_control_token_scope(43), Some(instance));
    app.control_closed(41);
    assert_eq!(app.claim_control_token_scope(41), None);
    app.stop_program_control_now();
    app.retire_control_programs();
    assert_eq!(app.claim_control_token_scope(42), None);
    assert!(app.control_connection_live(43));
    assert!(!app.control_connection_live(44));
    assert_eq!(
        app.claim_control_token_scope(43),
        cfg!(unix).then_some(TokenScope::Server)
    );
    app.control_closed(43);
    app.pump();

    let mut revoked: Vec<_> = engine
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. }
                if name == crate::control_methods::DEVTOOLS_REVOKE_CALL =>
            {
                args["grant"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    revoked.sort();
    let mut expected = vec![41, 42];
    if cfg!(windows) {
        expected.push(43);
    }
    assert_eq!(
        revoked,
        expected
            .into_iter()
            .map(token_grant_for_connection)
            .collect::<Vec<_>>()
    );
}

#[test]
#[cfg(any(unix, windows))]
fn revoking_a_key_retires_only_its_peers_and_revokes_each_issued_token_once() {
    let (app, engine) = coordinator_with_control(true);
    let dir = tempfile::tempdir().expect("a data folder");
    let gate = app.control_gate();
    engine.set_service_handler(crate::control_methods::DEVTOOLS_REVOKE_CALL, |_, _| {
        Ok(serde_json::json!({"revoked": true}))
    });
    let now = now_seconds();
    let until = now + HALF_HOUR_SECONDS;
    let program = peer("agent");
    let key = program.approval_key().expect("a key");
    let approval = program.approval(&key, now, Some(until));
    crate::control_approvals::add(dir.path(), approval, now).expect("save");
    let _first = live_with(&gate, 51, &key, until);
    let _second = live_with(&gate, 52, &key, until);
    let _other = live_with(&gate, 53, "other", until);
    assert_eq!(
        app.claim_control_token_scope(51),
        Some(TokenScope::Grant {
            id: token_grant_for_connection(51),
            until: Some(until),
        })
    );
    assert!(app.revoke_control_key(dir.path(), &key).expect("revoke"));
    assert!(!app.control_connection_live(51));
    assert_eq!(app.claim_control_token_scope(52), None);
    assert!(app.control_connection_live(53));
    app.control_closed(51);
    app.pump();
    let revoked: Vec<_> = engine
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            ardia_engine::mock::MockCall::Service { name, args, .. }
                if name == crate::control_methods::DEVTOOLS_REVOKE_CALL =>
            {
                Some(args["grant"].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(revoked, [token_grant_for_connection(51)]);
}

#[test]
#[cfg(any(unix, windows))]
fn a_program_approved_as_control_turns_off_is_never_admitted() {
    let (app, _) = coordinator_with_control(true);
    let gate = app.control_gate();
    let (peer, _other) = PeerHandle::pair();
    app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", false),
        from_sync: false,
    })
    .expect("off");
    app.retire_control_programs();
    assert_eq!(
        app.register_live(&gate, 41, program_grant(), peer),
        Err(Outcome::Off)
    );
    assert!(!app.control_connection_live(41));
    let instance = Grant {
        instance: true,
        ..Grant::default()
    };
    let (peer, _other) = PeerHandle::pair();
    assert!(app.register_live(&gate, 42, instance, peer).is_ok());
}

#[test]
#[cfg(any(unix, windows))]
fn an_answer_that_lands_after_control_turned_off_refuses_the_waiters() {
    let (app, _) = coordinator_with_control(true);
    let gate = app.control_gate();
    let (peer, _other) = PeerHandle::pair();
    let (sender, admitted) = std::sync::mpsc::sync_channel(1);
    {
        let mut state = gate.state.lock();
        state.senders.insert(43, sender);
        state.waiting_peers.insert(43, peer);
    }
    let ended = vec![Ended {
        ask: 1,
        outcome: Outcome::Always,
        admit: true,
        grant: program_grant(),
        connections: vec![43],
        counted_under: crate::counted::carried(),
    }];
    app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", false),
        from_sync: false,
    })
    .expect("off");
    app.retire_control_programs();
    app.deliver(&gate, ended);
    assert!(matches!(
        admitted.try_recv(),
        Ok(Admission::Refused(Outcome::Off))
    ));
    assert!(!app.control_connection_live(43));
}

#[test]
fn background_instances_only_show_the_question_when_a_test_asks() {
    let policy = Policy::default();
    assert!(shown_window_unavailable(true, &policy));
    assert!(!shown_window_unavailable(false, &policy));
    let shown = Policy {
        shown_in_background: true,
        ..Policy::default()
    };
    assert!(!shown_window_unavailable(true, &shown));
}
