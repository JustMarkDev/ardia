use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::common::*;
use ardia_shell::materialize::MaterializeStats;
use ardia_shell::snapshot::{Handlers, MAX_DEPTH, Node, NodeKind, SnapshotStats};
use ardia_shell::style::{StyleCache, compile};
use ardia_shell::{
    EngineLimits, ErrorKind, HostModule, Materializer, MountSpec, NativeWidget,
    NativeWidgetRegistry, Signature, Snapshot, ThemePalette, WidgetContext,
};
use gpui::{AnyElement, App, Context, IntoElement, Modifiers, Render, TestAppContext, Window};
use serde_json::json;
use smallvec::smallvec;

const LOOP_ONCE: &str = r#"
import { View, text } from "ardia/ui";
import { firstRun } from "ardia/once";
export default class Loop extends View {
  render() {
    if (firstRun()) { while (true) {} }
    return text("recovered");
  }
}
"#;

const HEALTHY: &str = r#"import { text } from "ardia/ui"; export default () => text("healthy");"#;

#[gpui::test]
fn an_infinite_render_loop_is_interrupted_and_the_runtime_recovers(app: &mut TestAppContext) {
    let runtime = spawn(
        config(&[("loop.js", LOOP_ONCE), ("healthy.js", HEALTHY)]).host_module(once_module()),
    );
    let started = Instant::now();
    let (view, mut cx) = open(app, &runtime, MountSpec::new("loop.js"));
    let elapsed = started.elapsed();
    let (kind, message) = failure(&view, &mut cx).expect("the loop was interrupted");
    eprintln!("chaos: while(true) in render interrupted after {elapsed:?} ({message})");
    assert_eq!(kind, ErrorKind::Timeout);
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    let (other, mut other_cx) = open(app, &runtime, MountSpec::new("healthy.js"));
    assert_eq!(view_texts(&other, &mut other_cx), vec!["healthy"]);
    let reload = cx
        .debug_bounds("shell-reload")
        .expect("the error card shows a Reload button");
    cx.simulate_click(reload.center(), Modifiers::none());
    wait_for_text(&view, &mut cx, "recovered");
    assert_eq!(
        runtime
            .stats()
            .engine_starts
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
}

#[gpui::test]
fn throws_in_render_and_handlers_become_inline_errors(app: &mut TestAppContext) {
    let render_throw = r#"export default () => { throw new TypeError("render exploded"); };"#;
    let handler_throw = r#"
import { div } from "ardia/ui";
export default () => div().class("size-full").onClick(() => { throw new Error("handler exploded"); });
"#;
    let async_throw = r#"
import { div } from "ardia/ui";
export default () => div().class("size-full").onClick(async () => { await null; throw new Error("async exploded"); });
"#;
    let handler_loop = r#"
import { div } from "ardia/ui";
export default () => div().class("size-full").onClick(() => { while (true) {} });
"#;
    let runtime = spawn(config(&[
        ("render.js", render_throw),
        ("handler.js", handler_throw),
        ("async.js", async_throw),
        ("handler_loop.js", handler_loop),
    ]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("render.js"));
    let (kind, message) = failure(&view, &mut cx).unwrap();
    assert_eq!(kind, ErrorKind::Exception);
    assert!(message.contains("render exploded"), "{message}");
    for (file, expected_kind, expected) in [
        ("handler.js", ErrorKind::Exception, "handler exploded"),
        ("async.js", ErrorKind::Exception, "async exploded"),
        ("handler_loop.js", ErrorKind::Timeout, "turn budget"),
    ] {
        let (view, mut cx) = open(app, &runtime, MountSpec::new(file));
        assert!(
            failure(&view, &mut cx).is_none(),
            "{file} renders before the click"
        );
        click_center(&mut cx);
        wait_for(&view, &mut cx, file, |view| view.failure().is_some());
        let (kind, message) = failure(&view, &mut cx).unwrap();
        assert_eq!(kind, expected_kind, "{file}: {message}");
        assert!(message.contains(expected), "{file}: {message}");
    }
}

#[gpui::test]
fn heap_exhaustion_is_contained_and_reload_starts_a_fresh_engine(app: &mut TestAppContext) {
    let hog = r#"
import { text } from "ardia/ui";
import { firstRun } from "ardia/once";
export default function Hog() {
  if (firstRun()) {
    const hoard = [];
    while (true) hoard.push(new Array(100000).fill(hoard.length));
  }
  return text("fresh");
}
"#;
    let once = once_module();
    let limits = EngineLimits {
        memory_bytes: 16 * 1024 * 1024,
        turn_budget: Duration::from_secs(5),
        ..EngineLimits::default()
    };
    let runtime = spawn(config(&[("hog.js", hog)]).limits(limits).host_module(once));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("hog.js"));
    let (kind, message) = failure(&view, &mut cx).expect("the hog was stopped");
    eprintln!("chaos: heap exhaustion contained ({message})");
    assert_eq!(kind, ErrorKind::OutOfMemory, "{message}");
    view.update(&mut cx, |view, cx| view.reload(cx));
    wait_for_text(&view, &mut cx, "fresh");
    assert_eq!(
        runtime
            .stats()
            .engine_starts
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
}

#[gpui::test]
fn deep_recursion_and_microtask_floods_are_contained(app: &mut TestAppContext) {
    let recursion = r#"const dive = (n) => dive(n + 1) + 1; export default () => dive(0);"#;
    let flood = r#"
import { text } from "ardia/ui";
export default function Flood() { (async () => { while (true) await null; })(); return text("flooding"); }
"#;
    let panic_host = r#"import { boom } from "ardia/chaos"; export default () => boom();"#;
    let module =
        HostModule::new("ardia/chaos").sync_fn("boom", Signature::new(), |_| panic!("host bug"));
    let runtime = spawn(
        config(&[
            ("recursion.js", recursion),
            ("flood.js", flood),
            ("panic.js", panic_host),
        ])
        .host_module(module),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("recursion.js"));
    let (kind, message) = failure(&view, &mut cx).unwrap();
    assert_eq!(kind, ErrorKind::Exception, "{message}");
    let (view, mut cx) = open(app, &runtime, MountSpec::new("flood.js"));
    let (kind, message) = failure(&view, &mut cx).unwrap();
    assert_eq!(kind, ErrorKind::Timeout, "{message}");
    let (view, mut cx) = open(app, &runtime, MountSpec::new("panic.js"));
    let (kind, message) = failure(&view, &mut cx).unwrap();
    assert_eq!(kind, ErrorKind::Exception);
    assert!(message.contains("panicked"), "{message}");
}

const HOSTILE_STYLES: &str = r##"
import { div, text } from "ardia/ui";
export default function Hostile() {
  let node = text("leaf");
  for (let depth = 0; depth < 10000; depth++) node = div().class("p-[1]").child(node);
  return div()
    .w(NaN).h(Infinity).p(-999999).rounded(-5).gap(1e999).opacity(NaN).text_size(-4).border(Infinity)
    .min_w("1e30px").max_h("-50%").m("NaNrem").bg("rgba(NaN, 0, 0, 1)").text_color("#zzzzzz")
    .class("w-[NaN] h-[-Infinity] size-[1e39] rounded-[-1e9] border-[NaN] opacity-[Infinity] line-clamp-1e9 leading-[-3] gap-[-1px]")
    .child(node);
}
"##;

#[gpui::test]
fn hostile_lengths_and_extreme_nesting_never_panic(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("hostile.js", HOSTILE_STYLES)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("hostile.js"));
    assert!(
        failure(&view, &mut cx).is_none(),
        "{:?}",
        failure(&view, &mut cx)
    );
    let snapshot = snapshot(&view, &mut cx).unwrap();
    assert!(
        snapshot.stats.dropped_for_depth > 9000,
        "{:?}",
        snapshot.stats
    );
    assert!(snapshot.stats.unknown_classes > 0);
    let materialized = view.read_with(&cx, |view, _| view.metrics());
    assert!(materialized.last_materialize_stats.elements as usize <= MAX_DEPTH + 2);
    for _ in 0..3 {
        view.update(&mut cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
}

struct Harness {
    snapshot: Arc<Snapshot>,
    widgets: Arc<NativeWidgetRegistry>,
    palette: ThemePalette,
    sink: ardia_shell::runtime::EventSink,
    stats: MaterializeStats,
}

impl Render for Harness {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (element, stats) = Materializer {
            snapshot: &self.snapshot,
            widgets: &self.widgets,
            palette: &self.palette,
            sink: &self.sink,
            image_loader: None,
        }
        .build(window, cx);
        self.stats = stats;
        element
    }
}

struct Exploding;

impl NativeWidget for Exploding {
    fn render(&self, _: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        panic!("native widget bug")
    }
}

#[gpui::test]
fn malformed_snapshots_and_panicking_widgets_materialize_totally(app: &mut TestAppContext) {
    let runtime = spawn(config(&[("healthy.js", HEALTHY)]));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("healthy.js"));
    let palette = ThemePalette::dark();
    let style = Arc::new(compile("flex p-[NaN] w-[1e40] bg-[#12]", &palette));
    let node = |kind: NodeKind, children: &[u32]| Node {
        kind,
        style: Some(0),
        handlers: Handlers {
            click: Some(9),
            hover: Some(10),
            ..Handlers::default()
        },
        key: None,
        children: children.iter().copied().collect(),
    };
    let snapshot = Arc::new(Snapshot {
        generation: 1,
        event_seq: 0,
        nodes: vec![
            node(NodeKind::Div, &[0, 1, 2, 3, 4, 5, 999, u32::MAX]),
            node(
                NodeKind::Widget(Arc::new(ardia_shell::snapshot::WidgetNode {
                    name: "Exploding".into(),
                    props: json!({ "deep": [[[[]]]] }),
                    events: Vec::new(),
                })),
                &[],
            ),
            node(NodeKind::Slot("nowhere".into()), &[]),
            node(NodeKind::Image("".into()), &[]),
            node(NodeKind::Svg("missing.svg".into()), &[]),
            Node {
                style: Some(77),
                children: smallvec![0, 1, 5],
                ..Node::div()
            },
        ],
        styles: vec![style],
        key_handlers: vec![],
        stats: SnapshotStats::default(),
    });
    let mut widgets = NativeWidgetRegistry::new();
    widgets.register("Exploding", Arc::new(Exploding)).unwrap();
    let widgets = Arc::new(widgets);
    let sink = runtime.event_sink(view_id(&view, &mut cx));
    let cases = [
        (snapshot, 6),
        (
            Arc::new(Snapshot {
                nodes: Vec::new(),
                ..Snapshot::empty(0)
            }),
            0,
        ),
    ];
    for (case, least_skipped) in cases {
        let harness = Harness {
            snapshot: case,
            widgets: widgets.clone(),
            palette: palette.clone(),
            sink: sink.clone(),
            stats: MaterializeStats::default(),
        };
        let (window, window_cx) = app.add_window_view(move |_, _| harness);
        let mut window_cx = window_cx.clone();
        window_cx.run_until_parked();
        for _ in 0..3 {
            window.update(&mut window_cx, |_, cx| cx.notify());
            window_cx.run_until_parked();
        }
        let stats = window.read_with(&window_cx, |harness, _| harness.stats);
        eprintln!("chaos: malformed snapshot materialized with {stats:?}");
        assert!(stats.skipped >= least_skipped, "{stats:?}");
    }
    let mut cache = StyleCache::new(Arc::new(palette));
    for garbage in [
        "",
        "{",
        "[]",
        "{\"g\":1}",
        "{\"g\":-1,\"n\":[]}",
        "{\"g\":1,\"n\":[[0,1,2,3,4,5,6]]}",
    ] {
        let _ = Snapshot::from_wire(garbage, &mut cache, 10);
    }
}
