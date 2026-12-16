use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::common::{TIMEOUT, config, spawn};
use ardia_shell::{
    Emitted, HostModule, MAX_QUEUED_EMIT_BYTES, Mailbox, MountSpec, ShellRuntime, Signature,
};
use serde_json::json;

const PROBE: &str = r#"
import { tick, holding, hold, probe } from "ardia/probe";
holding.on(() => hold());
tick.on(() => probe());
"#;

thread_local! {
    static SCOPE: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
}

struct Gate {
    entered: Receiver<()>,
    release: Sender<()>,
}

fn probe_module(seen: Arc<Mutex<Vec<Option<String>>>>) -> (HostModule, Gate) {
    let (entered_tx, entered) = channel();
    let (release, release_rx) = channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let module = HostModule::new("ardia/probe")
        .event("tick", "number")
        .event("holding", "null")
        .event("chunk", "string")
        .sync_fn("hold", Signature::new(), move |_| {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv_timeout(TIMEOUT);
            Ok(json!(null))
        })
        .sync_fn("probe", Signature::new(), move |_| {
            let scope = SCOPE.with(|scope| scope.borrow().as_deref().map(str::to_owned));
            seen.lock().unwrap().push(scope);
            Ok(json!(null))
        });
    (module, Gate { entered, release })
}

const RENDERS_PROBE: &str = r#"
import { tick, holding, hold, probe } from "ardia/probe";
import { div, text } from "ardia/ui";
holding.on(() => hold());
export default function View(props, cx) {
  const [count, setCount] = cx.useState(0);
  const started = cx.useRef(false);
  if (!started.current) {
    started.current = true;
    tick.on((n) => setCount(n));
  }
  probe();
  return div().child(text(`${count}`));
}
"#;

const CASCADE_PROBE: &str = r#"
import { tick, holding, hold, probe } from "ardia/probe";
import { text } from "ardia/ui";
holding.on(() => hold());
let left = 0;
export default function View(props, cx) {
  const [count, setCount] = cx.useState(0);
  const started = cx.useRef(false);
  if (!started.current) {
    started.current = true;
    tick.on((n) => {
      left = 20;
      setCount(n);
    });
  }
  if (left > 0) {
    left -= 1;
    probe();
    if (left > 0) cx.notify();
  }
  return text(`${count}`);
}
"#;

fn held_runtime(
    now: Arc<Mutex<Option<Arc<str>>>>,
) -> (ShellRuntime, Gate, Arc<Mutex<Vec<Option<String>>>>) {
    let (runtime, gate, seen) = carried_runtime(now, &[("probe.js", PROBE)]);
    runtime
        .load_blocking("probe.js", TIMEOUT)
        .expect("the probe module loads");
    (runtime, gate, seen)
}

fn carried_runtime(
    now: Arc<Mutex<Option<Arc<str>>>>,
    files: &[(&str, &str)],
) -> (ShellRuntime, Gate, Arc<Mutex<Vec<Option<String>>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (module, gate) = probe_module(Arc::clone(&seen));
    let stamp_now = Arc::clone(&now);
    let runtime = spawn(config(files).host_module(module).carry(
        move || stamp_now.lock().unwrap().clone(),
        |stamp, run| {
            SCOPE.with(|scope| *scope.borrow_mut() = stamp.clone());
            run();
            SCOPE.with(|scope| *scope.borrow_mut() = None);
        },
    ));
    (runtime, gate, seen)
}

fn hold_the_worker(runtime: &ShellRuntime, gate: &Gate) {
    let holding = runtime.emitter("ardia/probe", "holding").unwrap();
    assert!(holding.emit(&json!(null)));
    gate.entered
        .recv_timeout(TIMEOUT)
        .expect("the worker is held inside a host call");
}

#[test]
fn queued_work_runs_under_the_scope_it_was_queued_with() {
    let now: Arc<Mutex<Option<Arc<str>>>> = Arc::new(Mutex::new(Some(Arc::from("loading"))));
    let (runtime, gate, seen) = held_runtime(Arc::clone(&now));
    *now.lock().unwrap() = Some(Arc::from("busy"));
    hold_the_worker(&runtime, &gate);
    *now.lock().unwrap() = Some(Arc::from("before opt-in"));
    let tick = runtime.emitter("ardia/probe", "tick").unwrap();
    assert!(tick.emit(&json!(1)));
    *now.lock().unwrap() = Some(Arc::from("after opt-in"));
    gate.release.send(()).unwrap();
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(
        *seen.lock().unwrap(),
        vec![Some("before opt-in".to_owned())],
        "work queued before opt-in never counts under the later consent"
    );
    *now.lock().unwrap() = None;
    assert!(tick.emit(&json!(2)));
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(seen.lock().unwrap().last(), Some(&None));
    assert!(runtime.shutdown(TIMEOUT));
}

#[test]
fn queued_host_events_stay_inside_their_byte_budget_and_wait_for_room() {
    let now = Arc::new(Mutex::new(None));
    let (runtime, gate, _) = held_runtime(now);
    hold_the_worker(&runtime, &gate);
    let chunk = runtime.emitter("ardia/probe", "chunk").unwrap();
    let payload = json!("x".repeat(1024 * 1024));
    let mut accepted = 0;
    while chunk.emit(&payload) {
        accepted += 1;
        assert!(accepted <= 64, "the queue never filled");
    }
    assert!(accepted >= 1);
    assert!(
        runtime.queued_emit_bytes() <= MAX_QUEUED_EMIT_BYTES,
        "{} bytes queued",
        runtime.queued_emit_bytes()
    );
    let started = Instant::now();
    assert_eq!(
        chunk.emit_waiting(
            &payload,
            Instant::now() + Duration::from_millis(100),
            &|| true
        ),
        Emitted::Full
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| false),
        Emitted::Gone,
        "a producer whose plugin stopped gives up at once"
    );
    let waiting = {
        let chunk = chunk.clone();
        let payload = payload.clone();
        std::thread::spawn(move || chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| true))
    };
    std::thread::sleep(Duration::from_millis(50));
    gate.release.send(()).unwrap();
    assert_eq!(waiting.join().unwrap(), Emitted::Sent);
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(
        runtime.queued_emit_bytes(),
        0,
        "handled events give their bytes back"
    );
    assert!(runtime.shutdown(TIMEOUT));
    assert_eq!(
        chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| true),
        Emitted::Gone
    );
    assert!(!chunk.emit(&payload));
}

#[test]
fn a_single_event_over_the_byte_budget_is_refused_even_on_an_empty_queue() {
    let now = Arc::new(Mutex::new(None));
    let (runtime, _gate, _) = held_runtime(now);
    let chunk = runtime.emitter("ardia/probe", "chunk").unwrap();
    let payload = json!("x".repeat(MAX_QUEUED_EMIT_BYTES + 1));
    assert_eq!(runtime.queued_emit_bytes(), 0);
    assert!(!chunk.emit(&payload));
    let started = Instant::now();
    assert_eq!(
        chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| true),
        Emitted::TooLarge
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "an event that can never fit isn't waited on"
    );
    assert_eq!(runtime.queued_emit_bytes(), 0);
    assert!(chunk.emit(&json!("small")));
    assert!(runtime.barrier(TIMEOUT));
    assert!(runtime.shutdown(TIMEOUT));
}

#[test]
fn a_view_dirtied_before_opt_in_renders_under_its_own_consent_in_a_mixed_batch() {
    let now: Arc<Mutex<Option<Arc<str>>>> = Arc::new(Mutex::new(Some(Arc::from("mounting"))));
    let (runtime, gate, seen) = carried_runtime(Arc::clone(&now), &[("view.js", RENDERS_PROBE)]);
    runtime.mount(MountSpec::new("view.js"), Arc::new(Mailbox::new(None)));
    assert!(runtime.barrier(TIMEOUT));
    let mounted = std::mem::take(&mut *seen.lock().unwrap());
    assert!(!mounted.is_empty(), "the view rendered when it mounted");
    assert!(
        mounted
            .iter()
            .all(|scope| scope.as_deref() == Some("mounting"))
    );
    hold_the_worker(&runtime, &gate);
    *now.lock().unwrap() = Some(Arc::from("before opt-in"));
    let tick = runtime.emitter("ardia/probe", "tick").unwrap();
    assert!(tick.emit(&json!(1)));
    *now.lock().unwrap() = Some(Arc::from("after opt-in"));
    let chunk = runtime.emitter("ardia/probe", "chunk").unwrap();
    assert!(chunk.emit(&json!("later")));
    gate.release.send(()).unwrap();
    assert!(runtime.barrier(TIMEOUT));
    let rendered = seen.lock().unwrap().clone();
    assert!(!rendered.is_empty(), "the tick re-rendered the view");
    assert!(
        rendered
            .iter()
            .all(|scope| scope.as_deref() == Some("before opt-in")),
        "the render a pre-opt-in event caused never counts under the later consent: {rendered:?}"
    );
    assert!(runtime.shutdown(TIMEOUT));
}

#[test]
fn a_render_cascade_longer_than_one_turn_keeps_the_consent_it_started_under() {
    let now: Arc<Mutex<Option<Arc<str>>>> = Arc::new(Mutex::new(Some(Arc::from("mounting"))));
    let (runtime, gate, seen) = carried_runtime(Arc::clone(&now), &[("view.js", CASCADE_PROBE)]);
    runtime.mount(MountSpec::new("view.js"), Arc::new(Mailbox::new(None)));
    assert!(runtime.barrier(TIMEOUT));
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing probes until the tick"
    );
    hold_the_worker(&runtime, &gate);
    *now.lock().unwrap() = Some(Arc::from("before opt-in"));
    let tick = runtime.emitter("ardia/probe", "tick").unwrap();
    assert!(tick.emit(&json!(1)));
    *now.lock().unwrap() = Some(Arc::from("after opt-in"));
    let chunk = runtime.emitter("ardia/probe", "chunk").unwrap();
    assert!(chunk.emit(&json!("later")));
    gate.release.send(()).unwrap();
    for _ in 0..4 {
        assert!(runtime.barrier(TIMEOUT));
    }
    let rendered = seen.lock().unwrap().clone();
    assert_eq!(
        rendered.len(),
        20,
        "the cascade outlived {} render passes",
        ardia_shell::runtime::MAX_CASCADE_RENDERS
    );
    assert!(
        rendered
            .iter()
            .all(|scope| scope.as_deref() == Some("before opt-in")),
        "a render deferred past the cascade cap keeps the consent that dirtied it: {rendered:?}"
    );
    assert!(runtime.shutdown(TIMEOUT));
}
