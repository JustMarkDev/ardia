use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use ardia_engine::{EngineError, EngineResult};
use oo7::zbus;
use oo7::zbus::zvariant::{Signature, Type, Value};
use serde::Deserialize;

use crate::coordinator::AppCoordinator;
use crate::sync_engine::actions::ActionContext;

const POLKIT_SERVICE: &str = "org.freedesktop.PolicyKit1";
const POLKIT_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const POLKIT_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const POLKIT_ACTION: &str = "dev.ardia.linux.reauthenticate";
const ALLOW_USER_INTERACTION: u32 = 1;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(3);

static NEXT_CANCELLATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize)]
struct PolkitResult {
    authorized: bool,
    challenge: bool,
    details: HashMap<String, String>,
}

impl Type for PolkitResult {
    const SIGNATURE: &'static Signature =
        <(bool, bool, HashMap<String, String>) as Type>::SIGNATURE;
}

fn next_cancellation_id() -> String {
    format!(
        "ardia-sync-reauth-{}",
        NEXT_CANCELLATION.fetch_add(1, Ordering::Relaxed)
    )
}

fn is_granted(result: &PolkitResult) -> bool {
    result.authorized
        && !result.challenge
        && result.details.get("polkit.dismissed").map(String::as_str) != Some("true")
}

async fn with_timeout<T>(limit: Duration, work: impl std::future::Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async move { Some(work.await) }, async move {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}

async fn check_polkit() -> bool {
    let Some(connection) = with_timeout(CONNECT_TIMEOUT, zbus::Connection::system()).await else {
        log::warn!("[sync] device owner check timed out connecting to system D-Bus");
        return false;
    };
    let connection = match connection {
        Ok(connection) => connection,
        Err(problem) => {
            log::warn!("[sync] device owner check unavailable on Linux: {problem}");
            return false;
        }
    };
    let Some(unique) = connection
        .unique_name()
        .map(|name| name.as_str().to_owned())
    else {
        log::warn!("[sync] device owner check missing D-Bus unique name");
        return false;
    };
    let mut subject_details: HashMap<&str, Value<'_>> = HashMap::new();
    subject_details.insert("name", Value::from(unique.as_str()));
    let subject = ("system-bus-name", subject_details);
    let details: HashMap<&str, &str> = HashMap::new();
    let cancellation = next_cancellation_id();
    let reply = with_timeout(
        PROMPT_TIMEOUT,
        connection.call_method(
            Some(POLKIT_SERVICE),
            POLKIT_PATH,
            Some(POLKIT_INTERFACE),
            "CheckAuthorization",
            &(
                subject,
                POLKIT_ACTION,
                details,
                ALLOW_USER_INTERACTION,
                cancellation.as_str(),
            ),
        ),
    )
    .await;
    let Some(reply) = reply else {
        let _ = with_timeout(
            CANCEL_TIMEOUT,
            connection.call_method(
                Some(POLKIT_SERVICE),
                POLKIT_PATH,
                Some(POLKIT_INTERFACE),
                "CancelCheckAuthorization",
                &(cancellation.as_str(),),
            ),
        )
        .await;
        log::warn!("[sync] device owner check timed out on Linux");
        return false;
    };
    let reply = match reply {
        Ok(reply) => reply,
        Err(problem) => {
            log::warn!("[sync] device owner check failed on Linux: {problem}");
            return false;
        }
    };
    match reply.body().deserialize::<PolkitResult>() {
        Ok(result) => is_granted(&result),
        Err(problem) => {
            log::warn!("[sync] unreadable Polkit reply on Linux: {problem}");
            false
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EngineAnswer {
    Granted,
    Denied,
    Unanswered,
}

fn engine_answer(reply: EngineResult<serde_json::Value>) -> EngineAnswer {
    match reply {
        Ok(reply) if reply.get("granted").and_then(serde_json::Value::as_bool) == Some(true) => {
            EngineAnswer::Granted
        }
        Ok(_) => EngineAnswer::Denied,
        Err(EngineError::MissingService(_)) => EngineAnswer::Unanswered,
        Err(problem) => {
            log::warn!("[sync] device owner check refused by the engine on Linux: {problem}");
            EngineAnswer::Denied
        }
    }
}

type EngineReply = Option<EngineResult<serde_json::Value>>;

fn ask_last_active_profile(app: &AppCoordinator, reply: mpsc::SyncSender<EngineReply>) {
    let profile = app.store().snapshot().last_active_profile();
    app.with_service_profile(&profile, move |app, dir| {
        let (Some(dir), Some(engine)) = (dir, app.engine()) else {
            let _ = reply.send(None);
            return;
        };
        let asked = ardia_engine::Services::new(engine.as_ref(), &dir)
            .engine()
            .confirm_sync_owner();
        app.spawn(async move {
            let _ = reply.send(Some(asked.await));
        });
    });
}

fn ask_engine(context: &ActionContext) -> EngineAnswer {
    let host = context.host();
    let (tx, reply) = mpsc::sync_channel(1);
    if context
        .on_main(move |app| ask_last_active_profile(app, tx))
        .is_none()
    {
        return EngineAnswer::Unanswered;
    }
    loop {
        match reply.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(answer)) => return engine_answer(answer),
            Ok(None) => return EngineAnswer::Unanswered,
            Err(mpsc::RecvTimeoutError::Disconnected) => return EngineAnswer::Denied,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if host.quitting() || host.app_shutting_down() {
            return EngineAnswer::Denied;
        }
    }
}

fn decide(answer: EngineAnswer, polkit: impl FnOnce() -> bool) -> bool {
    match answer {
        EngineAnswer::Granted => true,
        EngineAnswer::Denied => false,
        EngineAnswer::Unanswered => polkit(),
    }
}

pub(crate) fn confirm_disclosure(context: &ActionContext, reason: &str) -> bool {
    crate::sync_engine::owner_check::confirm_with_evaluator(reason, |_| {
        let answer = ask_engine(context);
        log::info!("[sync] device owner check on Linux: the engine answered {answer:?}");
        decide(answer, || async_io::block_on(check_polkit()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polkit_result_signature_and_authorization_rules_match_spec() {
        assert_eq!(PolkitResult::SIGNATURE.to_string(), "(bba{ss})");
        let call = zbus::Message::method_call(POLKIT_PATH, "CheckAuthorization")
            .unwrap()
            .destination(POLKIT_SERVICE)
            .unwrap()
            .interface(POLKIT_INTERFACE)
            .unwrap()
            .build(&())
            .unwrap();
        let reply = zbus::Message::method_return(&call.header())
            .unwrap()
            .build(&((true, false, HashMap::<String, String>::new()),))
            .unwrap();
        let decoded: PolkitResult = reply.body().deserialize().unwrap();
        assert!(is_granted(&decoded));
        let dismissed = HashMap::from([("polkit.dismissed".into(), "true".into())]);
        for (authorized, challenge, details) in [
            (true, true, HashMap::new()),
            (false, false, HashMap::new()),
            (true, false, dismissed),
        ] {
            assert!(!is_granted(&PolkitResult {
                authorized,
                challenge,
                details,
            }));
        }
        assert_ne!(next_cancellation_id(), next_cancellation_id());
    }

    fn engine_says(reply: serde_json::Value) -> EngineAnswer {
        let engine = ardia_engine::MockBrowserEngine::started();
        engine.set_service_handler("ac_sync_owner_confirm", move |_, args| {
            assert_eq!(args, &serde_json::json!({}));
            Ok(reply.clone())
        });
        engine_answer(futures::executor::block_on(
            ardia_engine::Services::new(&engine, "/profile")
                .engine()
                .confirm_sync_owner(),
        ))
    }

    #[test]
    fn an_unloaded_profile_is_loaded_again_before_the_engine_is_asked() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("linux-reauth-unloaded"),
        ));
        let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        mock.set_service_handler("ac_sync_owner_confirm", |_, _| {
            Ok(serde_json::json!({ "granted": true }))
        });
        let app = AppCoordinator::new(
            store,
            mock.clone(),
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        let settle = || {
            for _ in 0..24 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        settle();
        let profile = app.store().snapshot().last_active_profile();
        let loaded = app.engine_profile(&profile).expect("a loaded profile");
        ardia_engine::BrowserEngine::release_profile(mock.as_ref(), loaded).unwrap();
        let (tx, reply) = mpsc::sync_channel(1);
        ask_last_active_profile(&app, tx);
        settle();
        let answer = reply
            .try_recv()
            .expect("one answer")
            .expect("the engine was asked");
        assert_eq!(engine_answer(answer), EngineAnswer::Granted);
    }

    #[test]
    fn the_engine_answers_for_the_owner_and_polkit_runs_only_when_it_cannot() {
        let granted = engine_says(serde_json::json!({ "granted": true }));
        let denied = engine_says(serde_json::json!({ "granted": false }));
        let unavailable = engine_says(serde_json::json!({
            "error": "OS authentication is unavailable on this platform"
        }));
        let older_engine = engine_says(serde_json::json!({ "error": "unknown engine service" }));
        assert_eq!(granted, EngineAnswer::Granted);
        assert_eq!(denied, EngineAnswer::Denied);
        assert_eq!(unavailable, EngineAnswer::Denied);
        assert_eq!(older_engine, EngineAnswer::Unanswered);
        assert_eq!(
            engine_answer(Ok(serde_json::json!({ "granted": "true" }))),
            EngineAnswer::Denied
        );
        let polkit_never = || panic!("the engine answered, so polkit must not be asked");
        assert!(decide(granted, polkit_never));
        assert!(!decide(denied, polkit_never));
        assert!(!decide(unavailable, polkit_never));
        assert!(decide(EngineAnswer::Unanswered, || true));
        assert!(!decide(older_engine, || false));
    }
}
