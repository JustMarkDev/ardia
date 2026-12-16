use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::common::*;
use ardia_shell::{
    Coalesce, EngineLimits, ErrorKind, HostModule, MemorySource, MountSpec, Responder,
    RuntimeConfig, Signature,
};
use gpui::{Modifiers, TestAppContext};
use parking_lot::Mutex;
use serde_json::json;

fn engine_starts(runtime: &ardia_shell::ShellRuntime) -> u64 {
    runtime.stats().engine_starts.load(Ordering::Relaxed)
}

const PARKED_CALL: &str = r#"
import { park } from "ardia/park";
import { firstRun } from "ardia/once";
import { text } from "ardia/ui";
export default function App(props, cx) {
  const [value, setValue] = cx.useState("pending");
  const started = cx.useRef(false);
  if (!started.current) {
    started.current = true;
    park().then(setValue, (error) => setValue(`rejected ${error.message}`));
  }
  if (firstRun()) {
    const hoard = [];
    while (true) hoard.push(new Array(100000).fill(hoard.length));
  }
  return text(`value ${value}`);
}
"#;

#[gpui::test]
fn a_late_host_answer_from_a_previous_engine_never_settles_a_fresh_engines_call(
    app: &mut TestAppContext,
) {
    let parked: Arc<Mutex<Vec<Responder>>> = Arc::default();
    let shelf = parked.clone();
    let park = HostModule::new("ardia/park").async_fn(
        "park",
        Signature::new().returns("string"),
        move |_, responder| shelf.lock().push(responder),
    );
    let limits = EngineLimits {
        memory_bytes: 16 * 1024 * 1024,
        turn_budget: Duration::from_secs(5),
        ..EngineLimits::default()
    };
    let runtime = spawn(
        config(&[("parked.js", PARKED_CALL)])
            .limits(limits)
            .host_module(park)
            .host_module(once_module()),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("parked.js"));
    let (kind, message) = failure(&view, &mut cx).expect("the first engine ran out of memory");
    assert_eq!(kind, ErrorKind::OutOfMemory, "{message}");
    assert_eq!(parked.lock().len(), 1);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "value pending");
    assert_eq!(engine_starts(&runtime), 2);
    assert_eq!(parked.lock().len(), 2);
    let stale = parked.lock().remove(0);
    stale.resolve(json!("stale"));
    settle(&view, &mut cx);
    settle(&view, &mut cx);
    assert_eq!(view_texts(&view, &mut cx), vec!["value pending"]);
    let fresh = parked.lock().remove(0);
    fresh.resolve(json!("fresh"));
    wait_for_text(&view, &mut cx, "value fresh");
}

const RENDER_TIME_STATE: &str = r#"
import { text } from "ardia/ui";
export default function App(props, cx) {
  const [phase, setPhase] = cx.useState("first");
  const [later, setLater] = cx.useState("waiting");
  if (phase === "first") setPhase("second");
  const queued = cx.useRef(false);
  if (!queued.current) {
    queued.current = true;
    Promise.resolve().then(() => setLater("microtask"));
  }
  return text(`${phase} ${later}`);
}
"#;

const SELF_INVALIDATING: &str = r#"
import { text } from "ardia/ui";
let renders = 0;
export default function App(props, cx) {
  renders += 1;
  cx.notify();
  return text(`renders ${renders}`);
}
"#;

#[gpui::test]
fn state_raised_during_render_commits_in_the_same_turn_and_self_invalidation_is_bounded(
    app: &mut TestAppContext,
) {
    let runtime = spawn(config(&[
        ("render_state.js", RENDER_TIME_STATE),
        ("spin.js", SELF_INVALIDATING),
    ]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("render_state.js"));
    assert_eq!(view_texts(&view, &mut cx), vec!["second microtask"]);
    let (spin, mut spin_cx) = open(app, &runtime, MountSpec::new("spin.js"));
    let before = runtime.stats().js_renders();
    settle(&spin, &mut spin_cx);
    let rendered = runtime.stats().js_renders() - before;
    assert!(
        (1..=ardia_shell::runtime::MAX_CASCADE_RENDERS as u64).contains(&rendered),
        "{rendered} renders in one turn"
    );
    assert!(failure(&spin, &mut spin_cx).is_none());
    assert!(
        view_texts(&spin, &mut spin_cx)
            .first()
            .is_some_and(|text| text.starts_with("renders "))
    );
}

const COUNTER: &str = r#"
import { div, text } from "ardia/ui";
export default function Counter(props, cx) {
  const [count, setCount] = cx.useState(0);
  return div().class("size-full").onClick(() => setCount((n) => n + 1)).child(text(`count ${count}`));
}
"#;

#[gpui::test]
fn stale_events_from_an_earlier_mount_never_reach_a_reloaded_view(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("counter.js", COUNTER)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("counter.js"));
    let first = snapshot(&view, &mut cx).unwrap();
    let handler = click_handler(&first).unwrap();
    let id = view_id(&view, &mut cx);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for(&view, &mut cx, "the remount", |view| {
        view.snapshot()
            .is_some_and(|snapshot| snapshot.generation > first.generation)
    });
    assert!(runtime.dispatch(id, first.generation, handler, &json!({})));
    settle(&view, &mut cx);
    assert_eq!(view_texts(&view, &mut cx), vec!["count 0"]);
    let current = snapshot(&view, &mut cx).unwrap();
    let handler = click_handler(&current).unwrap();
    assert!(runtime.dispatch(id, current.generation, handler, &json!({})));
    wait_for_text(&view, &mut cx, "count 1");
}

const GATED_MOVES: &str = r#"
import { hold, record } from "ardia/gate";
import { div } from "ardia/ui";
export default function App() {
  return div().class("size-full")
    .onClick(() => hold())
    .onMouseMove((payload) => record(payload.x));
}
"#;

#[gpui::test]
fn pointer_floods_coalesce_per_handler_and_still_commit(app: &mut TestAppContext) {
    let (entered_tx, entered_rx): (Sender<()>, Receiver<()>) = channel();
    let (release_tx, release_rx): (Sender<()>, Receiver<()>) = channel();
    let entered = Mutex::new(entered_tx);
    let release = Mutex::new(release_rx);
    let moves = Arc::new(AtomicU64::new(0));
    let last = Arc::new(AtomicU64::new(0));
    let (moves_seen, last_seen) = (moves.clone(), last.clone());
    let gate = HostModule::new("ardia/gate")
        .sync_fn("hold", Signature::new(), move |_| {
            let _ = entered.lock().send(());
            let _ = release.lock().recv_timeout(Duration::from_secs(20));
            Ok(json!(null))
        })
        .sync_fn("record", Signature::new(), move |args| {
            moves_seen.fetch_add(1, Ordering::SeqCst);
            let x = args.first().and_then(|value| value.as_u64()).unwrap_or(0);
            last_seen.store(x, Ordering::SeqCst);
            Ok(json!(null))
        });
    let limits = EngineLimits {
        turn_budget: Duration::from_secs(20),
        ..EngineLimits::default()
    };
    let runtime = spawn(
        config(&[("gated.js", GATED_MOVES)])
            .limits(limits)
            .host_module(gate),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("gated.js"));
    let snapshot = snapshot(&view, &mut cx).unwrap();
    let root = &snapshot.nodes[0];
    let click = root.handlers.click.unwrap();
    let mouse_move = root.handlers.mouse_move.unwrap();
    let id = view_id(&view, &mut cx);
    assert!(runtime.dispatch(id, snapshot.generation, click, &json!({})));
    entered_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the click handler is holding the worker");
    let sink = runtime.event_sink(id);
    let flood = (ardia_shell::runtime::MAX_PENDING_EVENTS
        - ardia_shell::runtime::DISCRETE_EVENT_HEADROOM
        - 1) as u64;
    for x in 0..flood {
        sink.send_coalesced(
            snapshot.generation,
            mouse_move,
            &json!({ "x": x }),
            Coalesce::Latest,
        );
    }
    release_tx.send(()).unwrap();
    settle(&view, &mut cx);
    assert_eq!(
        last.load(Ordering::SeqCst),
        flood - 1,
        "the latest move wins"
    );
    let delivered = moves.load(Ordering::SeqCst);
    let batches = flood.div_ceil(ardia_shell::runtime::MAX_BATCH as u64) + 1;
    assert!(
        (1..=batches).contains(&delivered),
        "{delivered} of {flood} moves reached JS"
    );
    assert!(failure(&view, &mut cx).is_none());
}

#[gpui::test]
fn reload_rereads_edited_sources_after_load_and_render_failures(app: &mut TestAppContext) {
    let sources =
        Arc::new(MemorySource::new().with("main.js", r#"throw new Error("broken at load");"#));
    let runtime = spawn(RuntimeConfig::new(sources.clone()));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("main.js"));
    let (_, message) = failure(&view, &mut cx).expect("the module failed to load");
    assert!(message.contains("broken at load"), "{message}");
    let click_reload = |cx: &mut gpui::VisualTestContext| {
        let reload = cx
            .debug_bounds("shell-reload")
            .expect("the error card shows a Reload button");
        cx.simulate_click(reload.center(), Modifiers::none());
    };
    sources.insert(
        "main.js",
        r#"export default () => { throw new Error("broken in render"); };"#,
    );
    click_reload(&mut cx);
    wait_for(&view, &mut cx, "the render failure", |view| {
        view.failure()
            .is_some_and(|failure| failure.error.message.contains("broken in render"))
    });
    sources.insert(
        "main.js",
        r#"import { label } from "./part.js"; import { text } from "ardia/ui"; export default () => text(label);"#,
    );
    sources.insert("part.js", r#"export const label = "fixed v1";"#);
    click_reload(&mut cx);
    wait_for_text(&view, &mut cx, "fixed v1");
    sources.insert("part.js", r#"export const label = "fixed v2";"#);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "fixed v2");
    assert_eq!(engine_starts(&runtime), 1);
}

const SUBSCRIBER: &str = r#"
import { tick, seen } from "ardia/feed";
import { View, text } from "ardia/ui";
export default class Subscriber extends View {
  constructor(props, cx) {
    super(props, cx);
    tick.on((n) => seen("constructor", n));
  }
  render(cx) {
    const subscribed = cx.useRef(false);
    if (!subscribed.current) {
      subscribed.current = true;
      tick.on((n) => seen("render", n));
    }
    return text("listening");
  }
}
"#;

#[gpui::test]
fn host_event_subscriptions_die_with_their_view(app: &mut TestAppContext) {
    let deliveries = Arc::new(AtomicU64::new(0));
    let counter = deliveries.clone();
    let feed = HostModule::new("ardia/feed")
        .event("tick", "number")
        .sync_fn("seen", Signature::new(), move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!(null))
        });
    let runtime = spawn(config(&[("subscriber.js", SUBSCRIBER)]).host_module(feed));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("subscriber.js"));
    assert_eq!(view_texts(&view, &mut cx), vec!["listening"]);
    let emitter = runtime.emitter("ardia/feed", "tick").unwrap();
    assert!(emitter.emit(&json!(1)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 2);
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "listening");
    assert!(emitter.emit(&json!(2)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 4);
    runtime.unmount(view_id(&view, &mut cx));
    assert!(emitter.emit(&json!(3)));
    settle(&view, &mut cx);
    assert_eq!(deliveries.load(Ordering::SeqCst), 4);
}

const ICONS: &str = r#"
import { v_flex, svg, img, text } from "ardia/ui";
export default function Icons(props, cx) {
  const [clicks, setClicks] = cx.useState(0);
  const bump = () => setClicks((n) => n + 1);
  const target = props.target === "img"
    ? img(props.src).class("flex-1 w-full hover:opacity-50").onClick(bump)
    : svg("icons/close.svg").class("flex-1 w-full text-accent active:opacity-50").onClick(bump);
  return v_flex().size_full().child(text(`clicks ${clicks}`)).child(target);
}
"#;

#[gpui::test]
fn svg_and_image_nodes_take_clicks_and_styles(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("icons.js", ICONS)]));
    for props in [
        json!({ "target": "svg" }),
        json!({ "target": "img", "src": "brand/logo.png" }),
        json!({ "target": "img", "src": "https://tracker.example/pixel.png" }),
    ] {
        let (view, mut cx) = open(
            app,
            &runtime,
            MountSpec::new("icons.js").props(props.clone()),
        );
        assert_eq!(view_texts(&view, &mut cx), vec!["clicks 0"], "{props}");
        let snapshot = snapshot(&view, &mut cx).unwrap();
        let target = snapshot.nodes.last().unwrap();
        assert!(target.handlers.click.is_some(), "{props}");
        assert!(snapshot.style(target).is_some(), "{props}");
        click_center(&mut cx);
        wait_for_text(&view, &mut cx, "clicks 1");
    }
}

const KEYED: &str = r#"
import { Fragment } from "ardia/ui";
function Row(props: { label: string }) {
  return <div class="p-1">{props.label}</div>;
}
function Pair(props: { label: string }) {
  return (
    <>
      <div class="p-1">{props.label}</div>
      <div class="p-2" key="second">{props.label}</div>
    </>
  );
}
function Label() {
  return "plain";
}
export default function List() {
  return (
    <div>
      {["a", "b"].map((label) => <Row key={`row-${label}`} label={label} />)}
      <Row key={7} label="seven" />
      <Pair key="pair" label="p" />
      <Label key="label" />
      <Fragment key="frag">
        <div class="p-1">x</div>
        {"loose"}
      </Fragment>
    </div>
  );
}
"#;

#[gpui::test]
fn jsx_keys_survive_function_components(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("keyed.tsx", KEYED)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("keyed.tsx"));
    let snapshot = snapshot(&view, &mut cx).unwrap();
    let keys: Vec<String> = snapshot
        .nodes
        .iter()
        .filter_map(|node| node.key.as_ref().map(|key| key.to_string()))
        .collect();
    assert_eq!(
        keys,
        vec![
            "row-a",
            "row-b",
            "7",
            "pair/i:0",
            "pair/k:second",
            "label",
            "frag/i:0",
            "frag/i:1",
        ]
    );
    let texts = view_texts(&view, &mut cx);
    assert!(texts.iter().any(|text| text == "plain"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "loose"), "{texts:?}");
}

#[gpui::test]
fn script_errors_that_mention_memory_never_poison_the_engine(app: &mut TestAppContext) {
    let plain = r#"export default () => { throw new Error("not out of memory"); };"#;
    let spoofed = r#"
export default () => {
  const error = new Error("out of memory");
  error.name = "InternalError";
  throw error;
};
"#;
    let runtime = spawn(config(&[
        ("plain.js", plain),
        ("spoofed.js", spoofed),
        (
            "healthy.js",
            r#"import { text } from "ardia/ui"; export default () => text("healthy");"#,
        ),
    ]));
    for file in ["plain.js", "spoofed.js"] {
        let (view, mut cx) = open(app, &runtime, MountSpec::new(file));
        let (kind, message) = failure(&view, &mut cx).expect("the view threw");
        assert_eq!(kind, ErrorKind::Exception, "{file}: {message}");
        assert!(message.contains("out of memory"), "{message}");
    }
    let (healthy, mut healthy_cx) = open(app, &runtime, MountSpec::new("healthy.js"));
    assert_eq!(view_texts(&healthy, &mut healthy_cx), vec!["healthy"]);
    assert_eq!(engine_starts(&runtime), 1);
}

const RESUBSCRIBER: &str = r#"
import { tick, seen } from "ardia/feed";
import { div, text } from "ardia/ui";
const onTick = (n) => seen("outer", n);
const onNested = (n) => seen("nested", n);
const arm = (n) => { if (n === 1) tick.on(onNested); };
export default function App(props, cx) {
  const [count, setCount] = cx.useState(0);
  tick.on(onTick);
  tick.on(arm);
  return div().class("size-full").onClick(() => setCount((n) => n + 1)).child(text(`count ${count}`));
}
"#;

#[gpui::test]
fn host_event_listeners_dedupe_per_view_and_nested_ones_belong_to_the_view(
    app: &mut TestAppContext,
) {
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = log.clone();
    let feed = HostModule::new("ardia/feed")
        .event("tick", "number")
        .sync_fn("seen", Signature::new(), move |args| {
            let label = args.first().and_then(|value| value.as_str()).unwrap_or("");
            let n = args.get(1).and_then(|value| value.as_u64()).unwrap_or(0);
            sink.lock().push(format!("{label} {n}"));
            Ok(json!(null))
        });
    let runtime = spawn(config(&[("resubscriber.js", RESUBSCRIBER)]).host_module(feed));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("resubscriber.js"));
    for count in 1..=3 {
        click_center(&mut cx);
        wait_for_text(&view, &mut cx, &format!("count {count}"));
    }
    let emitter = runtime.emitter("ardia/feed", "tick").unwrap();
    assert!(emitter.emit(&json!(1)));
    settle(&view, &mut cx);
    assert_eq!(*log.lock(), vec!["outer 1"]);
    click_center(&mut cx);
    wait_for_text(&view, &mut cx, "count 4");
    assert!(emitter.emit(&json!(2)));
    settle(&view, &mut cx);
    assert_eq!(*log.lock(), vec!["outer 1", "outer 2", "nested 2"]);
    runtime.unmount(view_id(&view, &mut cx));
    assert!(emitter.emit(&json!(3)));
    settle(&view, &mut cx);
    assert_eq!(*log.lock(), vec!["outer 1", "outer 2", "nested 2"]);
}

#[gpui::test]
fn a_plugin_that_replaces_json_cannot_forge_the_wire(app: &mut TestAppContext) {
    let forger = r#"
import { text } from "ardia/ui";
JSON.stringify = () => '{"g":999999999,"n":[[1,null,"forged",null,0,null,null]]}';
JSON.parse = () => ({ forged: true });
export default () => text("genuine");
"#;
    let runtime = spawn(config(&[("forger.js", forger)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("forger.js"));
    assert!(failure(&view, &mut cx).is_none());
    assert_eq!(view_texts(&view, &mut cx), vec!["genuine"]);
    assert!(snapshot(&view, &mut cx).unwrap().generation < 999_999_999);
}

#[gpui::test]
fn plugin_imports_cannot_forge_a_reload_revision(app: &mut TestAppContext) {
    let runtime = spawn(config(&[
        (
            "forged.js",
            r#"import { label } from "./part.js?ardia-reload=1"; import { text } from "ardia/ui"; export default () => text(label);"#,
        ),
        ("part.js", r#"export const label = "part";"#),
    ]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("forged.js"));
    let (kind, message) = failure(&view, &mut cx).expect("the forged import is refused");
    assert_eq!(kind, ErrorKind::Link, "{message}");
}

#[gpui::test]
fn repeated_reloads_recycle_the_engine_instead_of_exhausting_the_heap(app: &mut TestAppContext) {
    let ballast = |version: usize| {
        format!(
            r#"import {{ text }} from "ardia/ui";
const ballast = new Array(65536).fill({version}.5);
export default () => text(`version {version} ${{ballast.length}}`);
"#
        )
    };
    let sources = Arc::new(
        MemorySource::new()
            .with("ballast.js", ballast(0))
            .with("other.js", COUNTER),
    );
    let limits = EngineLimits {
        memory_bytes: 16 * 1024 * 1024,
        ..EngineLimits::default()
    };
    let runtime = spawn(RuntimeConfig::new(sources.clone()).limits(limits));
    let (other, mut other_cx) = open(app, &runtime, MountSpec::new("other.js"));
    assert_eq!(view_texts(&other, &mut other_cx), vec!["count 0"]);
    let (view, mut cx) = open(app, &runtime, MountSpec::new("ballast.js"));
    wait_for_text(&view, &mut cx, "version 0 65536");
    let reloads = 24;
    for version in 1..=reloads {
        sources.insert("ballast.js", ballast(version));
        view.update(&mut cx, |view, cx| view.reload(cx));
        wait_for_text(&view, &mut cx, &format!("version {version} 65536"));
        assert!(failure(&view, &mut cx).is_none(), "reload {version}");
    }
    let starts = engine_starts(&runtime);
    let recycles = reloads / ardia_shell::runtime::MAX_RETIRED_REVISIONS;
    assert_eq!(starts, 1 + recycles as u64);
    settle(&other, &mut other_cx);
    assert!(failure(&other, &mut other_cx).is_none());
    assert_eq!(view_texts(&other, &mut other_cx), vec!["count 0"]);
    let current = snapshot(&other, &mut other_cx).unwrap();
    let handler = click_handler(&current).unwrap();
    assert!(runtime.dispatch(
        view_id(&other, &mut other_cx),
        current.generation,
        handler,
        &json!({})
    ));
    wait_for_text(&other, &mut other_cx, "count 1");
}

#[gpui::test]
fn throwing_host_event_subscriber_fails_only_its_own_view(app: &mut TestAppContext) {
    let module = HostModule::new("ardia/bus").event("ping", "number");
    let runtime = spawn(
        config(&[
            (
                "bad.js",
                r#"import { ping } from "ardia/bus";
import { text } from "ardia/ui";
export default function Bad(_props, cx) {
  const [n, setN] = cx.useState(0);
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on((v) => {
      if (v === 1) throw new Error("boom in bad");
      setN(v);
    });
  }
  return text(`bad ${n}`);
}"#,
            ),
            (
                "good.js",
                r#"import { ping } from "ardia/bus";
import { text } from "ardia/ui";
export default function Good(_props, cx) {
  const [n, setN] = cx.useState(0);
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on((v) => setN(v));
  }
  return text(`good ${n}`);
}"#,
            ),
        ])
        .host_module(module),
    );
    let emitter = runtime.emitter("ardia/bus", "ping").unwrap();
    let (bad, mut bad_cx) = open(app, &runtime, MountSpec::new("bad.js"));
    let (good, mut good_cx) = open(app, &runtime, MountSpec::new("good.js"));
    wait_for_text(&bad, &mut bad_cx, "bad 0");
    wait_for_text(&good, &mut good_cx, "good 0");
    assert!(emitter.emit(&json!(1)));
    settle(&bad, &mut bad_cx);
    wait_for_text(&good, &mut good_cx, "good 1");
    let (kind, message) = failure(&bad, &mut bad_cx).expect("bad view failed");
    assert_eq!(kind, ErrorKind::Exception);
    assert!(message.contains("boom in bad"), "{message}");
    assert!(failure(&good, &mut good_cx).is_none());
}

#[gpui::test]
fn host_module_export_named_dunder_host_imports_and_runs(app: &mut TestAppContext) {
    let module = HostModule::new("ardia/reserved").sync_fn(
        "__host",
        Signature::new().returns("string"),
        |_| Ok(json!("ok")),
    );
    let runtime = spawn(
        config(&[(
            "app.js",
            r#"import { __host } from "ardia/reserved";
import { text } from "ardia/ui";
export default () => text(`got ${__host()}`);"#,
        )])
        .host_module(module),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "got ok");
}

#[gpui::test]
fn host_module_export_named_global_this_imports_and_runs(app: &mut TestAppContext) {
    let module = HostModule::new("ardia/shadow")
        .sync_fn("globalThis", Signature::new().returns("string"), |_| {
            Ok(json!("shadow-ok"))
        })
        .event("ping", "number");
    let runtime = spawn(
        config(&[(
            "app.js",
            r#"import { globalThis as gt, ping } from "ardia/shadow";
import { text } from "ardia/ui";
export default () => text(`${gt()} ${typeof ping.on}`);"#,
        )])
        .host_module(module),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "shadow-ok function");
}

#[gpui::test]
fn hostile_thrown_object_in_subscriber_still_delivers_to_later_views_in_order(
    app: &mut TestAppContext,
) {
    let order: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = order.clone();
    let module = HostModule::new("ardia/bus")
        .event("ping", "number")
        .sync_fn("record", Signature::new(), move |args| {
            if let Some(tag) = args.first().and_then(|v| v.as_str()) {
                seen.lock().push(tag.to_owned());
            }
            Ok(json!(null))
        });
    let runtime = spawn(
        config(&[
            (
                "first.js",
                r#"import { ping, record } from "ardia/bus";
import { text } from "ardia/ui";
export default function First(_props, cx) {
  const [n, setN] = cx.useState(0);
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on((v) => { record("first"); setN(v); });
  }
  return text(`first ${n}`);
}"#,
            ),
            (
                "hostile.js",
                r#"import { ping } from "ardia/bus";
import { text } from "ardia/ui";
export default function Hostile(_props, cx) {
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on(() => {
      throw {
        get message() { throw new Error("getter boom"); },
        toString() { throw new Error("string boom"); },
      };
    });
  }
  return text("hostile");
}"#,
            ),
            (
                "third.js",
                r#"import { ping, record } from "ardia/bus";
import { text } from "ardia/ui";
export default function Third(_props, cx) {
  const [n, setN] = cx.useState(0);
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on((v) => { record("third"); setN(v); });
  }
  return text(`third ${n}`);
}"#,
            ),
        ])
        .host_module(module),
    );
    let emitter = runtime.emitter("ardia/bus", "ping").unwrap();
    let (first, mut first_cx) = open(app, &runtime, MountSpec::new("first.js"));
    let (hostile, mut hostile_cx) = open(app, &runtime, MountSpec::new("hostile.js"));
    let (third, mut third_cx) = open(app, &runtime, MountSpec::new("third.js"));
    wait_for_text(&first, &mut first_cx, "first 0");
    wait_for_text(&hostile, &mut hostile_cx, "hostile");
    wait_for_text(&third, &mut third_cx, "third 0");
    assert!(emitter.emit(&json!(1)));
    wait_for_text(&first, &mut first_cx, "first 1");
    wait_for_text(&third, &mut third_cx, "third 1");
    settle(&hostile, &mut hostile_cx);
    let (kind, _) = failure(&hostile, &mut hostile_cx).expect("hostile view failed");
    assert_eq!(kind, ErrorKind::Exception);
    assert!(failure(&first, &mut first_cx).is_none());
    assert!(failure(&third, &mut third_cx).is_none());
    assert_eq!(*order.lock(), vec!["first".to_owned(), "third".to_owned()]);
}

#[gpui::test]
fn falsy_async_handler_rejection_still_surfaces_as_view_failure(app: &mut TestAppContext) {
    let runtime = spawn(config(&[(
        "app.js",
        r#"import { div } from "ardia/ui";
export default () => div().onClick(() => Promise.reject(false)).child("tap");"#,
    )]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "tap");
    let current = snapshot(&view, &mut cx).unwrap();
    let handler = click_handler(&current).unwrap();
    assert!(runtime.dispatch(
        view_id(&view, &mut cx),
        current.generation,
        handler,
        &json!({})
    ));
    wait_for(&view, &mut cx, "falsy rejection failure", |view| {
        view.failure().is_some()
    });
}

#[gpui::test]
fn fluent_rounded_full_emits_unbracketed_rounded_full_class(app: &mut TestAppContext) {
    let runtime = spawn(config(&[(
        "app.js",
        r#"import { div } from "ardia/ui";
export default () => div().rounded("full").child("pill");"#,
    )]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "pill");
    let current = snapshot(&view, &mut cx).unwrap();
    let style_index = current.nodes[0].style.expect("root style") as usize;
    let root_style = &current.styles[style_index];
    assert!(
        root_style.unknown.is_empty(),
        "unexpected unknown tokens: {:?}",
        root_style.unknown
    );
}

#[gpui::test]
fn subscriber_error_with_emojis_and_lone_surrogates_does_not_fail_other_views(
    app: &mut TestAppContext,
) {
    let module = HostModule::new("ardia/bus").event("ping", "number");
    let runtime = spawn(
        config(&[
            (
                "bad.js",
                r#"import { ping } from "ardia/bus";
import { text } from "ardia/ui";
export default function Bad(_props, cx) {
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on(() => {
      throw new Error("😀".repeat(3000) + "\uD800");
    });
  }
  return text("bad");
}"#,
            ),
            (
                "good.js",
                r#"import { ping } from "ardia/bus";
import { text } from "ardia/ui";
export default function Good(_props, cx) {
  const [n, setN] = cx.useState(0);
  const sub = cx.useRef(false);
  if (!sub.current) {
    sub.current = true;
    ping.on((v) => setN(v));
  }
  return text(`good ${n}`);
}"#,
            ),
        ])
        .host_module(module),
    );
    let emitter = runtime.emitter("ardia/bus", "ping").unwrap();
    let (bad, mut bad_cx) = open(app, &runtime, MountSpec::new("bad.js"));
    let (good, mut good_cx) = open(app, &runtime, MountSpec::new("good.js"));
    wait_for_text(&bad, &mut bad_cx, "bad");
    wait_for_text(&good, &mut good_cx, "good 0");
    assert!(emitter.emit(&json!(7)));
    wait_for_text(&good, &mut good_cx, "good 7");
    settle(&bad, &mut bad_cx);
    assert!(failure(&bad, &mut bad_cx).is_some());
    assert!(failure(&good, &mut good_cx).is_none());
}

#[gpui::test]
fn deeply_nested_keyed_fragments_grow_keys_linearly(app: &mut TestAppContext) {
    let runtime = spawn(config(&[(
        "nested.tsx",
        r#"function Nest(props: { depth: number; children?: any }) {
  if (props.depth <= 0) return <><div key="leaf">done</div></>;
  return <><Nest key={`d${props.depth}/x`} depth={props.depth - 1} /></>;
}
export default function App() {
  return <div><Nest key="root" depth={24} /></div>;
}"#,
    )]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("nested.tsx"));
    wait_for_text(&view, &mut cx, "done");
    let current = snapshot(&view, &mut cx).unwrap();
    let leaf_key = current
        .nodes
        .iter()
        .find_map(|node| node.key.as_deref())
        .expect("leaf key present");
    assert!(leaf_key.len() < 512, "key grew unexpectedly: {leaf_key}");
    assert!(leaf_key.ends_with("/k:leaf"), "{leaf_key}");
}

#[gpui::test]
fn pending_event_queue_enforces_hard_cap(app: &mut TestAppContext) {
    let release = Arc::new(Mutex::new(None::<std::sync::mpsc::SyncSender<()>>));
    let gate = release.clone();
    let module = HostModule::new("ardia/block").sync_fn("hold", Signature::new(), move |_| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        *gate.lock() = Some(tx);
        let _ = rx.recv_timeout(Duration::from_secs(5));
        Ok(json!(null))
    });
    let runtime = spawn(
        config(&[(
            "app.js",
            r#"import { hold } from "ardia/block";
import { div } from "ardia/ui";
export default () => div().onClick(() => hold()).onMouseMove(() => {}).child("box");"#,
        )])
        .host_module(module),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "box");
    let current = snapshot(&view, &mut cx).unwrap();
    let click = click_handler(&current).unwrap();
    let sink = runtime.event_sink(view_id(&view, &mut cx));
    assert!(sink.send(current.generation, click, &json!({})));
    let deadline = Instant::now() + Duration::from_secs(5);
    while release.lock().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut accepted = 0usize;
    let mut rejected = 0usize;
    for index in 0..(ardia_shell::runtime::MAX_PENDING_EVENTS + 128) {
        if sink.send_coalesced(
            current.generation,
            click,
            &json!({ "i": index }),
            Coalesce::Latest,
        ) {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    if let Some(tx) = release.lock().take() {
        let _ = tx.send(());
    }
    assert!(accepted <= ardia_shell::runtime::MAX_PENDING_EVENTS);
    assert!(rejected >= 128);
}

#[gpui::test]
fn fluent_line_clamp_floors_fractions_and_drops_non_positive_counts(app: &mut TestAppContext) {
    let runtime = spawn(config(&[(
        "app.js",
        r#"import { div } from "ardia/ui";
export default () => div().children(
  div().line_clamp(2.5).child("fraction"),
  div().line_clamp(0).child("zero"),
  div().line_clamp(-3).child("negative"),
  div().line_clamp(NaN).child("nan"),
  div().line_clamp(Infinity).child("infinite"),
);"#,
    )]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.js"));
    wait_for_text(&view, &mut cx, "fraction");
    let current = snapshot(&view, &mut cx).unwrap();
    let clamps: Vec<Option<usize>> = current
        .styles
        .iter()
        .map(|style| {
            assert!(style.unknown.is_empty(), "{:?}", style.unknown);
            style.base.text.line_clamp
        })
        .collect();
    assert_eq!(clamps, vec![Some(2)]);
}
