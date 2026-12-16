use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_shell::{
    DirectorySource, HostModule, MountSpec, Node, Responder, RuntimeConfig, ShellRuntime,
    ShellView, Signature, Snapshot,
};
use ardia_state::TabId;
use ardia_state::windows::WindowKind;
use ardia_ui::chrome_slots::{self, Composition, SlotId, view_contribution};
use ardia_ui::shell_widgets::ardia_widgets;
use gpui::AppContext;
use gpui::{Bounds, Entity, Pixels, TestAppContext, px, size};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::{Opened, handle_of};

const SHELL_TIMEOUT: Duration = Duration::from_secs(30);
const OWNER: &str = "plugin:zen-tiling-shell";
const PAGE_A: usize = 0x5100;
const PAGE_B: usize = 0x5200;

fn open(cx: &mut TestAppContext) -> Opened {
    Opened::launch(cx, WindowKind::Main, "https://example.com/zen", |host| {
        host.enable_page_slots()
    })
}

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extras/plugins/zen-tiling-shell")
}

fn tab_json(tab: &TabId, active: bool) -> Value {
    json!({
        "id": tab.as_str(), "windowId": "zen-window", "url": "https://example.com/zen",
        "title": tab.as_str(), "profile": "p", "profileName": "Personal", "space": "Personal",
        "loading": false, "active": active, "pinned": false, "private": false
    })
}

fn tabs_module(first: &TabId, second: &TabId, activated: Arc<Mutex<Vec<String>>>) -> HostModule {
    let listed = json!([tab_json(first, true), tab_json(second, false)]);
    let current = tab_json(first, true);
    HostModule::new("ardia/tabs")
        .async_fn(
            "activate",
            Signature::new(),
            move |args: Vec<Value>, responder: Responder| {
                if let Some(tab) = args.first().and_then(Value::as_str) {
                    activated.lock().push(tab.to_owned());
                }
                responder.resolve(Value::Null)
            },
        )
        .sync_fn("list", Signature::new(), move |_: Vec<Value>| {
            Ok(listed.clone())
        })
        .sync_fn("active", Signature::new(), move |_: Vec<Value>| {
            Ok(current.clone())
        })
        .async_fn(
            "open",
            Signature::new(),
            |_: Vec<Value>, responder: Responder| responder.resolve(Value::Null),
        )
        .event("opened", "unknown")
        .event("updated", "unknown")
        .event("closed", "unknown")
        .event("activeChanged", "unknown")
}

fn chrome_module() -> HostModule {
    HostModule::new("ardia/chrome").event("command", "{ command: string }")
}

fn keyed<'a>(snapshot: &'a Snapshot, key: &str) -> Option<&'a Node> {
    snapshot
        .nodes
        .iter()
        .find(|node| node.key.as_deref() == Some(key))
}

fn settle_until(
    cx: &mut TestAppContext,
    opened: &Opened,
    shell: &Entity<ShellView>,
    what: &str,
    done: impl Fn(&Snapshot) -> bool,
) -> Arc<Snapshot> {
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        let snapshot = cx.update(|cx| {
            shell.update(cx, |view, cx| {
                view.flush(Duration::from_millis(200), cx);
                if let Some(failure) = view.failure() {
                    panic!("the shell failed: {}", failure.error.message);
                }
                view.snapshot().cloned()
            })
        });
        opened.settle(cx);
        if let Some(snapshot) = snapshot.filter(|snapshot| done(snapshot)) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "the shell never showed {what}");
    }
}

fn inside(bounds: Bounds<Pixels>, width: f32, height: f32) -> bool {
    bounds.origin.x >= px(0.0)
        && bounds.origin.y >= px(0.0)
        && bounds.right() <= px(width)
        && bounds.bottom() <= px(height)
        && bounds.size.width > px(0.0)
        && bounds.size.height > px(0.0)
}

#[gpui::test]
fn zen_tiling_shell_replaces_the_window_with_live_panes_and_restores_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    let activated: Arc<Mutex<Vec<String>>> = Arc::default();
    let runtime = ShellRuntime::spawn(
        RuntimeConfig::new(Arc::new(DirectorySource::new(plugin_dir())))
            .widgets(Arc::new(ardia_widgets()))
            .host_module(tabs_module(&first, &second, Arc::clone(&activated)))
            .host_module(chrome_module()),
    )
    .expect("the shell runtime starts");
    let shell = cx.update(|cx| {
        cx.new(|cx| ShellView::manual(runtime.clone(), MountSpec::new("src/shell.tsx"), cx))
    });
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                OWNER,
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let first_focused = format!("pane:{first}:focused");
    let second_focused = format!("pane:{second}:focused");
    let snapshot = settle_until(cx, &opened, &shell, "two panes", |snapshot| {
        keyed(snapshot, &first_focused).is_some()
            && keyed(snapshot, &format!("pane:{second}")).is_some()
    });
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    let report = opened.report(cx);
    assert!(report.live.len() >= 2, "{report:?}");
    assert!(report.live.contains(&first) && report.live.contains(&second));
    assert!(
        opened.bounds(cx, &format!("tab-icon:{first}")).is_some(),
        "the stock sidebar renders inside the embedded NativeSlot"
    );
    let slots = opened.host.measured_page_slots();
    for tab in [&first, &second] {
        assert!(
            slots.iter().any(|(measured, _)| measured == tab),
            "{tab} reports its page frame: {slots:?}"
        );
    }

    let viewport = |cx: &mut TestAppContext, tab: &TabId| {
        opened
            .bounds(cx, &format!("tab-viewport:{tab}"))
            .expect("a live viewport")
    };
    let before = [viewport(cx, &first), viewport(cx, &second)];
    assert!(
        before[0].right() <= before[1].origin.x,
        "the panes tile side by side"
    );
    let (width, height) = (1111.5_f32, 777.25_f32);
    opened
        .visual(cx)
        .simulate_resize(size(px(width), px(height)));
    opened.settle(cx);
    let after = [viewport(cx, &first), viewport(cx, &second)];
    assert_ne!(before, after, "resizing the window resizes the panes");
    for bounds in after {
        assert!(
            inside(bounds, width, height),
            "{bounds:?} stays in the window"
        );
    }
    assert!(after[0].right() <= after[1].origin.x);
    assert_eq!(opened.report(cx).live.len(), report.live.len());

    let title = keyed(&snapshot, &format!("pane-title:{second}"))
        .and_then(|node| node.handlers.click)
        .expect("the second pane's title takes clicks");
    let view_id = cx.update(|cx| shell.read(cx).view_id());
    assert!(runtime.dispatch(
        view_id,
        snapshot.generation,
        title,
        &json!({ "x": 0, "y": 0, "clickCount": 1, "modifiers": { "shift": false, "control": false, "alt": false, "platform": false } }),
    ));
    settle_until(
        cx,
        &opened,
        &shell,
        "focus on the second pane",
        |snapshot| {
            keyed(snapshot, &second_focused).is_some() && keyed(snapshot, &first_focused).is_none()
        },
    );
    assert!(
        activated.lock().contains(&second.to_string()),
        "focusing a pane activates its tab: {:?}",
        activated.lock()
    );
    let command = runtime
        .emitter("ardia/chrome", "command")
        .expect("the shell listens for commands");
    assert!(command.emit(&json!({ "command": "zen.focusPrevious" })));
    settle_until(
        cx,
        &opened,
        &shell,
        "focus back on the first pane",
        |snapshot| keyed(snapshot, &first_focused).is_some(),
    );
    assert_eq!(
        activated.lock().last().map(String::as_str),
        Some(first.as_str()),
        "Focus Previous activates the first pane's tab"
    );

    cx.update(|cx| assert!(chrome_slots::enter_safe_mode(cx)));
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "window-root-layer").is_none(),
        "Safe Mode brings the stock window back at once"
    );
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
    cx.update(|cx| assert!(chrome_slots::exit_safe_mode(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport:{second}"))
            .is_some()
    );

    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_none());
    assert!(opened.report(cx).mounted.is_empty());
    assert_eq!(
        cx.read(|cx| chrome_slots::owner_registrations(OWNER, cx)),
        0
    );
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}
