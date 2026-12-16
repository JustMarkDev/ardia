use std::sync::Arc;
use std::time::Duration;

use crate::common::*;
use ardia_shell::{
    HostModule, MountSpec, NativeWidget, NativeWidgetRegistry, NodeKind, ShellView, Signature,
    WidgetContext, WidgetEmitter,
};
use gpui::{AnyElement, App, Entity, IntoElement, TestAppContext, VisualTestContext, Window, div};
use parking_lot::Mutex;
use serde_json::{Value, json};

fn delayed_module() -> HostModule {
    HostModule::new("ardia/delayed")
        .async_fn(
            "later",
            Signature::new().param("value", "string").returns("string"),
            |args, responder| {
                let value = args
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(5));
                    responder.resolve(json!(format!("later:{value}")));
                });
            },
        )
        .async_fn(
            "refuse",
            Signature::new().returns("never"),
            |_, responder| responder.reject("denied by host"),
        )
}

struct Probe {
    emitter: Arc<Mutex<Option<WidgetEmitter>>>,
}

impl NativeWidget for Probe {
    fn props_type(&self) -> &str {
        "{ value?: string }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("change", "string"), ("submit", "string")]
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        *self.emitter.lock() = Some(cx.emitter);
        div().into_any_element()
    }
}

const APP: &str = r#"
import { Probe } from "ardia/widgets";
import { later, refuse } from "ardia/delayed";
async function* count() { yield 1; yield await later("2"); }
export default function App(_props: {}, cx: any) {
  const [draft, setDraft] = cx.useState("");
  const [log, setLog] = cx.useState("idle");
  return (
    <div
      class="size-full"
      onClick={async () => {
        const parts: unknown[] = [];
        for await (const item of count()) parts.push(item);
        try { await refuse(); } catch (error: any) { parts.push(error.message); }
        const native = String(Promise.prototype.then).includes("[native code]") && (globalThis as any).babelHelpers === undefined;
        setLog(`${parts.join("|")}|native:${native}`);
      }}
    >
      <Probe
        value={draft}
        onChange={(next: string) => setDraft(next.toUpperCase().slice(0, 3))}
        onSubmit={async () => { await later("sent"); setDraft(""); }}
      />
      <div>{log}</div>
    </div>
  );
}
"#;

fn probe_value(view: &ShellView) -> Option<(Value, u64)> {
    let snapshot = view.snapshot()?;
    snapshot.nodes.iter().find_map(|node| match &node.kind {
        NodeKind::Widget(widget) if widget.name.as_ref() == "Probe" => {
            Some((widget.props.get("value")?.clone(), snapshot.event_seq))
        }
        _ => None,
    })
}

fn emit(
    emitter: &Arc<Mutex<Option<WidgetEmitter>>>,
    view: &Entity<ShellView>,
    cx: &mut VisualTestContext,
    event: &str,
    text: &str,
    expected: &str,
) {
    let seq = emitter
        .lock()
        .clone()
        .expect("the probe captured its emitter")
        .emit_seq(event, &json!(text))
        .expect("the event was queued");
    wait_for(
        view,
        cx,
        &format!("{event} {text} answered with {expected}"),
        |view| {
            probe_value(view).is_some_and(|(value, seen)| seen >= seq && value == json!(expected))
        },
    );
}

#[gpui::test]
fn native_async_handlers_and_controlled_inputs_round_trip(app: &mut TestAppContext) {
    let emitter = Arc::new(Mutex::new(None));
    let mut widgets = NativeWidgetRegistry::new();
    widgets
        .register(
            "Probe",
            Arc::new(Probe {
                emitter: emitter.clone(),
            }),
        )
        .unwrap();
    let runtime = spawn(
        config(&[("app.tsx", APP)])
            .host_module(delayed_module())
            .widgets(Arc::new(widgets)),
    );
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.tsx"));
    click_center(&mut cx);
    wait_for_text(&view, &mut cx, "1|later:2|denied by host|native:true");
    emit(&emitter, &view, &mut cx, "change", "ab", "AB");
    emit(&emitter, &view, &mut cx, "change", "abcd", "ABC");
    emit(&emitter, &view, &mut cx, "change", "abcx", "ABC");
    emit(&emitter, &view, &mut cx, "submit", "ABC", "");
}

const QUEUED_APP: &str = r#"
import { Probe } from "ardia/widgets";
export default function App(_props: {}, cx: any) {
  const [draft, setDraft] = cx.useState("ABC");
  return (
    <Probe
      value={draft}
      onChange={(next: string) => {
        Promise.resolve().then(() => setDraft(next.toUpperCase().slice(0, 3)));
      }}
    />
  );
}
"#;

#[gpui::test]
fn queued_equal_value_setter_answers_a_rejected_keystroke(app: &mut TestAppContext) {
    let emitter = Arc::new(Mutex::new(None));
    let mut widgets = NativeWidgetRegistry::new();
    widgets
        .register(
            "Probe",
            Arc::new(Probe {
                emitter: emitter.clone(),
            }),
        )
        .unwrap();
    let runtime = spawn(config(&[("app.tsx", QUEUED_APP)]).widgets(Arc::new(widgets)));
    let (view, mut cx) = open(app, &runtime, MountSpec::new("app.tsx"));
    emit(&emitter, &view, &mut cx, "change", "abcx", "ABC");
}
