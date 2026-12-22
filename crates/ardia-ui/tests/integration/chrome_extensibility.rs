use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_shell::{MemorySource, MountSpec, RuntimeConfig, ShellRuntime, ShellView, ThemePalette};
use ardia_state::docks::{DockEdge, DockOp};
use ardia_state::model::PageEngine;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::FindState;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, TabId};
use ardia_ui::chrome_slots::{
    self, Composition, Contribution, DockPanel, SlotId, native_slot, view_contribution,
};
use ardia_ui::content::web_slot::page_hole;
use ardia_ui::keybindings::plugins::{
    KeyLayer, KeyOutcome, KeymapError, PluginBinding, PluginKeymapRegistry, ReservedKey, Stroke,
    safe_mode_stroke,
};
use ardia_ui::shell_widgets::ardia_widgets;
use ardia_ui::window::viewports::tab_viewport;
use ardia_ui::{MockUiHost, UiHost};
use gpui::AppContext;
use gpui::InteractiveElement;
use gpui::ParentElement;
use gpui::Styled;
use gpui::{
    AnyElement, Bounds, Context, Entity, IntoElement, Modifiers, Pixels, Render, TestAppContext,
    Window, div, point, px,
};
use serde_json::json;

#[path = "chrome_extensibility/sidebar.rs"]
mod sidebar_slots;
#[path = "chrome_extensibility/surfaces.rs"]
mod surface_slots;

use crate::common::{Opened, handle_of, owner_of};

const SHELL_TIMEOUT: Duration = Duration::from_secs(30);

impl Opened {
    fn open(cx: &mut TestAppContext, prepare: impl FnOnce(&MockUiHost)) -> Opened {
        Opened::open_kind(cx, WindowKind::Main, prepare)
    }

    fn open_kind(
        cx: &mut TestAppContext,
        kind: WindowKind,
        prepare: impl FnOnce(&MockUiHost),
    ) -> Opened {
        Opened::launch(cx, kind, "https://example.com/docs/start", prepare)
    }

    fn gpui_window(&self) -> gpui::WindowId {
        self.handle.window_id()
    }

    fn card(&self, cx: &mut TestAppContext) -> ardia_ui::window::layout::Rect {
        self.handle
            .read_with(cx, |view, _| view.chrome_layout().expect("a layout").card)
            .expect("the window is open")
    }
}

fn click(opened: &Opened, cx: &mut TestAppContext, selector: &str) {
    let bounds = opened.drawn(cx, selector);
    opened
        .visual(cx)
        .simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

const PAGE_A: usize = 0x1000;
const PAGE_B: usize = 0x2000;

#[gpui::test]
fn window_root_replacement_mounts_two_live_viewports_and_restores_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "stock chrome shows the active page"
    );
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "a background tab stays detached"
    );
    let stock_card = opened.card(cx);

    let (a, b) = (first.clone(), second.clone());
    let root = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "zen",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .size_full()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .w(px(300.0))
                                .h_full()
                                .child(tab_viewport(a.clone()).radius(8.0)),
                        )
                        .child(
                            div()
                                .w(px(300.0))
                                .h_full()
                                .relative()
                                .child(tab_viewport(b.clone()))
                                .child(
                                    div()
                                        .debug_selector(|| "zen-overlay".to_owned())
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .size(px(40.0))
                                        .child(page_hole(0.0)),
                                ),
                        )
                        .child(div().w(px(100.0)).h_full().child(tab_viewport(a.clone())))
                        .child(
                            div()
                                .debug_selector(|| "zen-sidebar".to_owned())
                                .w(px(200.0))
                                .h_full()
                                .relative()
                                .child(native_slot(Some(SlotId::SidebarRoot.as_str().into()))),
                        )
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);

    let report = opened.report(cx);
    assert_eq!(report.mounted, vec![first.clone(), second.clone()]);
    assert_eq!(report.live, vec![first.clone(), second.clone()]);
    assert!(
        report.duplicates > 0,
        "the second viewport of a tab is a duplicate"
    );
    assert_eq!(report.foreign, 0);
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    assert_eq!(
        owner_of(cx, PAGE_B),
        Some(me),
        "a plugin viewport mounts a background tab"
    );
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    let left = opened.drawn(cx, &format!("tab-viewport:{first}"));
    let right = opened.drawn(cx, &format!("tab-viewport:{second}"));
    assert!(right.left() >= left.right(), "{left:?} {right:?}");
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-duplicate:{first}"))
            .is_some()
    );
    assert!(opened.bounds(cx, "zen-sidebar").is_some());
    assert!(
        opened.bounds(cx, &format!("tab-icon:{first}")).is_some(),
        "the stock sidebar renders inside the embedded NativeSlot"
    );
    let slots = opened.host.measured_page_slots();
    for tab in [&first, &second] {
        assert_eq!(
            slots.iter().filter(|(measured, _)| measured == tab).count(),
            1,
            "{tab} is measured once even when mounted twice: {slots:?}"
        );
    }
    assert!(
        !opened.host.measured_page_holes_for(&second).is_empty(),
        "an overlay above a viewport cuts a page hole on Linux and Windows"
    );
    assert_eq!(
        opened.card(cx),
        stock_card,
        "a replaced root leaves the stock layout untouched"
    );

    opened
        .visual(cx)
        .simulate_keystrokes("escape escape escape");
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "window-root-layer").is_none(),
        "three escapes mute a replaced root and bring stock chrome back"
    );
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::WindowRoot, cx)));
    assert_eq!(owner_of(cx, PAGE_B), None);
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_some());
    opened
        .visual(cx)
        .simulate_keystrokes(ardia_ui::keybindings::SAFE_MODE_KEYS);
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "window-root-layer").is_none(),
        "the Safe Mode chord also restores stock chrome"
    );
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));

    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_none());
    assert!(opened.report(cx).mounted.is_empty());
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "stock chrome keeps the active page"
    );
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "an unmounted viewport tab detaches"
    );
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
}

#[gpui::test]
fn a_viewport_never_steals_another_windows_tab(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let foreign = TabId::new("tab-from-another-window");
    let handle = cx.update(|cx| {
        let foreign = foreign.clone();
        chrome_slots::register(
            Contribution::new(
                "p",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| tab_viewport(foreign.clone()).into_any_element(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let report = opened.report(cx);
    assert!(report.mounted.is_empty());
    assert!(report.foreign > 0);
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-unavailable:{foreign}"))
            .is_some()
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

fn badge(context: &chrome_slots::SlotContext<'_>, inner: Option<AnyElement>) -> AnyElement {
    let key = context.key.unwrap_or_default().to_owned();
    div()
        .relative()
        .children(inner)
        .child(
            div()
                .debug_selector(move || format!("plugin-badge:{key}"))
                .absolute()
                .top_0()
                .right_0()
                .size(px(6.0))
                .bg(gpui::red()),
        )
        .into_any_element()
}

#[gpui::test]
fn sidebar_tab_row_wrap_badges_every_row_and_keeps_default_rendering(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let icon = format!("tab-icon:{first}");
    let before = opened.drawn(cx, &icon);
    let wrap = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("badges", SlotId::SidebarTabRow, Composition::Wrap, badge),
            cx,
        )
    });
    opened.settle(cx);
    for tab in [&first, &second] {
        assert!(
            opened.bounds(cx, &format!("plugin-badge:{tab}")).is_some(),
            "{tab} is wrapped"
        );
        assert!(opened.bounds(cx, &format!("tab-icon:{tab}")).is_some());
    }
    assert_eq!(
        opened.bounds(cx, &icon),
        Some(before),
        "the default row does not move"
    );
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarTabRow, true, cx));
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("plugin-badge:{first}"))
            .is_none()
    );
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarTabRow, false, cx));
        assert!(wrap.dispose(cx));
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("plugin-badge:{first}"))
            .is_none()
    );
    assert_eq!(opened.bounds(cx, &icon), Some(before));
}

struct Panel {
    name: &'static str,
    kept: u32,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self.name;
        div()
            .debug_selector(move || format!("panel:{name}"))
            .size_full()
            .child(format!("{} {}", self.name, self.kept))
    }
}

struct Panicky;

fn plugin_bug() -> gpui::Div {
    panic!("a plugin view bug")
}

impl Render for Panicky {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        plugin_bug()
    }
}

#[gpui::test]
fn a_slot_view_that_panics_while_rendering_falls_back_without_breaking_the_window(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened.settle(cx);
    let stock = opened.card(cx);
    let tab_icon = format!("tab-icon:{first}");
    assert!(opened.bounds(cx, &tab_icon).is_some());
    let (footer, root) = cx.update(|cx| {
        let footer = chrome_slots::register(
            view_contribution(
                "panicky-row",
                SlotId::SidebarTabRow,
                Composition::Append,
                cx.new(|_| Panicky).into(),
            ),
            cx,
        );
        let root = chrome_slots::register(
            view_contribution(
                "panicky-root",
                SlotId::WindowRoot,
                Composition::Replace,
                cx.new(|_| Panicky).into(),
            ),
            cx,
        );
        (footer, root)
    });
    opened.settle(cx);
    assert_eq!(
        chrome_slots::portal_depth(),
        0,
        "an unwinding view leaves no portal frame behind"
    );
    assert!(
        opened.bounds(cx, &tab_icon).is_some(),
        "the replaced root falls back to stock chrome"
    );
    assert_eq!(opened.card(cx), stock);
    opened.settle(cx);
    assert_eq!(chrome_slots::portal_depth(), 0);
    assert!(opened.bounds(cx, &tab_icon).is_some());
    cx.update(|cx| {
        assert!(footer.dispose(cx));
        assert!(root.dispose(cx));
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, &tab_icon).is_some());
}

fn panel(
    cx: &mut TestAppContext,
    edge: DockEdge,
    name: &'static str,
) -> (Entity<Panel>, chrome_slots::SlotHandle) {
    cx.update(|cx| {
        let view = cx.new(|_| Panel { name, kept: 0 });
        let handle = chrome_slots::register_dock_panel(
            edge,
            DockPanel {
                id: name.into(),
                title: name.into(),
                owner: "dock-test".into(),
                view: view.clone().into(),
            },
            cx,
        );
        (view, handle)
    })
}

#[gpui::test]
fn four_edge_docks_reserve_room_switch_panels_persist_and_retain_context(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let stock = opened.card(cx);
    let (_, files) = panel(cx, DockEdge::Left, "files");
    let (chat, chat_handle) = panel(cx, DockEdge::Right, "chat");
    let (_, notes) = panel(cx, DockEdge::Right, "notes");
    let (_, timeline) = panel(cx, DockEdge::Top, "timeline");
    let (_, terminal) = panel(cx, DockEdge::Bottom, "terminal");
    opened.settle(cx);
    for edge in DockEdge::ALL {
        assert!(
            opened
                .bounds(cx, &format!("dock-rail-{}", edge.as_str()))
                .is_some(),
            "{edge:?} rail"
        );
    }
    let docked = opened.card(cx);
    assert!(
        docked.x > stock.x && docked.y > stock.y,
        "{stock:?} {docked:?}"
    );
    assert!(docked.right() < stock.right() && docked.bottom() < stock.bottom());
    assert!(
        opened.bounds(cx, "panel:chat").is_some(),
        "the first panel is active"
    );
    assert!(opened.bounds(cx, "panel:notes").is_none());

    cx.update(|cx| chat.update(cx, |panel, _| panel.kept = 7));
    click(&opened, cx, "dock-tab-right-notes");
    opened.settle(cx);
    assert_eq!(
        opened
            .state()
            .window(opened.window.as_str())
            .unwrap()
            .docks
            .right
            .active
            .as_deref(),
        Some("notes")
    );
    assert!(opened.bounds(cx, "panel:notes").is_some());
    assert!(opened.bounds(cx, "panel:chat").is_none());

    opened.act(cx, Action::ActivateTab { tab: second });
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "panel:notes").is_some(),
        "docks stay across tab switches"
    );
    click(&opened, cx, "dock-tab-right-chat");
    opened.settle(cx);
    assert_eq!(
        cx.read(|cx| chat.read(cx).kept),
        7,
        "a hidden panel keeps its state"
    );
    assert!(opened.bounds(cx, "panel:chat").is_some());
    opened.act(cx, Action::ActivateTab { tab: first });

    let rail = opened.drawn(cx, "dock-rail-left");
    let splitter = opened.drawn(cx, "dock-splitter-left");
    let mut visual = opened.visual(cx);
    let start = splitter.center();
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(start.x + px(20.0), start.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(start.x + px(80.0), start.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(start.x + px(80.0), start.y),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    opened.settle(cx);
    let resized = opened
        .state()
        .window(opened.window.as_str())
        .unwrap()
        .docks
        .left
        .size;
    let grown = opened.drawn(cx, "dock-rail-left");
    assert!(
        resized.is_some_and(|size| size > 320) && grown.size.width > rail.size.width,
        "{resized:?} {rail:?} {grown:?}"
    );

    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::Collapse {
                edge: DockEdge::Bottom,
            },
        },
    );
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-bottom").is_none());
    let saved = opened.state().to_session_value();
    let window_row = saved["windows"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["id"] == json!(opened.window.as_str()))
        })
        .or_else(|| saved["windows"].get(opened.window.as_str()))
        .cloned()
        .expect("the saved window");
    assert_eq!(window_row["docks"]["right"]["active"], json!("chat"));
    assert_eq!(window_row["docks"]["bottom"]["collapsed"], json!(true));
    let doc = match saved {
        serde_json::Value::Object(doc) => doc,
        other => panic!("not an object: {other}"),
    };
    let (data, _) = ardia_state::persistence::session::session_from_doc(
        doc,
        ardia_state::persistence::session::LoadOptions::default(),
    );
    let restored = BrowserState::from_session(data, ardia_state::store::now_ms());
    assert_eq!(
        restored.window(opened.window.as_str()).unwrap().docks,
        opened.state().window(opened.window.as_str()).unwrap().docks,
        "dock rails survive a session round trip"
    );

    cx.update(|cx| {
        for handle in [files, chat_handle, notes, timeline, terminal] {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert_eq!(
        opened.card(cx),
        stock,
        "with no panels the stock layout returns exactly"
    );
}

const ZEN_SHELL: &str = r##"
import { TextInput, LiquidGlass, Markdown, NativeSlot, TabViewport, DockArea, VirtualList } from "ardia/widgets";
export default function Zen(props: { a: string; b: string }, cx: any) {
  const [typed, setTyped] = cx.useState("");
  return (
    <div class="flex flex-row size-full">
      <div class="w-64 h-full relative">
        <LiquidGlass radius={12} />
        <NativeSlot name="sidebar.root" />
      </div>
      <div class="flex-1 h-full"><TabViewport tabId={props.a} radius={10} /></div>
      <div class="flex-1 h-full"><TabViewport tabId={props.b} /></div>
      <div class="w-64 h-full flex flex-col gap-2">
        <TextInput placeholder="Ask" value={typed} onChange={(value: string) => setTyped(value)} />
        <Markdown source={"# Zen\n\nA **tiling** shell."} />
        <div class="h-24"><VirtualList items={["one", "two", "three"]} /></div>
        <div class="flex-1"><DockArea edge="right" /></div>
      </div>
    </div>
  );
}
"##;

#[gpui::test]
fn ardia_widgets_render_inside_a_shell_view_that_replaces_window_root(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    let source = MemorySource::new();
    source.insert("zen.tsx", ZEN_SHELL);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .expect("the shell runtime starts");
    let spec =
        MountSpec::new("zen.tsx").props(json!({ "a": first.as_str(), "b": second.as_str() }));
    let shell = cx.update(|cx| cx.new(|cx| ShellView::manual(runtime.clone(), spec, cx)));
    let (_, dock) = panel(cx, DockEdge::Right, "chat");
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "zen",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        let live = cx.update(|cx| {
            shell.update(cx, |view, cx| {
                view.flush(SHELL_TIMEOUT, cx);
                view.snapshot().is_some() || view.failure().is_some()
            })
        });
        opened.settle(cx);
        if live {
            break;
        }
        assert!(Instant::now() < deadline, "the shell view never rendered");
    }
    let failure = cx.read(|cx| shell.read(cx).failure().map(|f| f.error.message.clone()));
    assert_eq!(failure, None);
    for selector in [
        "liquid-glass",
        "shell-text-input",
        "shell-markdown",
        "shell-virtual-list",
        "dock-rail-right",
        "panel:chat",
    ] {
        assert!(opened.bounds(cx, selector).is_some(), "{selector} renders");
    }
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
    let report = opened.report(cx);
    assert_eq!(report.live, vec![first, second], "{report:?}");
    let me = opened.gpui_window();
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    cx.update(|cx| {
        assert!(root.dispose(cx));
        assert!(dock.dispose(cx));
    });
    opened.settle(cx);
    assert_eq!(owner_of(cx, PAGE_B), None);
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

const FACES_SHELL: &str = r##"
import { NativeSlot, PinnedFolder, PinnedTile, StripTab, TabGroup, TabHoverCard, TabRow } from "ardia/widgets";
export default function Faces(_props: any, cx: any) {
  const [open, setOpen] = cx.useState(true);
  const [picked, setPicked] = cx.useState(null);
  const tab = {
    id: "plugin-tab",
    windowId: "plugin-window",
    url: "https://example.com/docs",
    title: "Docs",
    favicon: null,
    active: false,
    audible: true,
    muted: false,
    discarded: false,
    loading: false,
    unreadCount: 3,
  };
  const other = { ...tab, id: "plugin-other", url: "https://example.org/", title: "Other", audible: false };
  return (
    <div class="flex flex-row size-full">
      <div class="w-64 h-full relative"><NativeSlot name="sidebar.root" /></div>
      <div class="w-64 h-full flex flex-col">
        <PinnedTile {...tab} active width={60} />
        <TabRow {...tab} depth={1} loading />
        <StripTab {...tab} active width={150} />
        <PinnedFolder members={[tab, other]} width={60} />
        <TabGroup title="Work" color="blue" open={open} onToggle={(next: boolean) => setOpen(next)}>
          {open ? <TabRow {...other} /> : null}
        </TabGroup>
      </div>
      <div class="w-72 h-full flex flex-col">
        <TabHoverCard
          {...tab}
          homeUrl="https://example.com/"
          discarded={picked === "sleep"}
          actions={[
            { id: "pin", icon: "pin", label: "Pin" },
            { id: "sleep", icon: "moon.zzz", label: "Sleep", active: picked === "sleep" },
          ]}
          onAction={(id: string) => setPicked(id)}
        />
      </div>
    </div>
  );
}
"##;

#[gpui::test]
fn tab_face_widgets_draw_chrome_sized_faces_from_plain_tab_data(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let source = MemorySource::new();
    source.insert("faces.tsx", FACES_SHELL);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .expect("the shell runtime starts");
    let shell = cx.update(|cx| {
        cx.new(|cx| ShellView::manual(runtime.clone(), MountSpec::new("faces.tsx"), cx))
    });
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "faces",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        let live = cx.update(|cx| {
            shell.update(cx, |view, cx| {
                view.flush(SHELL_TIMEOUT, cx);
                view.snapshot().is_some() || view.failure().is_some()
            })
        });
        opened.settle(cx);
        if live {
            break;
        }
        assert!(Instant::now() < deadline, "the shell view never rendered");
    }
    let failure = cx.read(|cx| shell.read(cx).failure().map(|f| f.error.message.clone()));
    assert_eq!(failure, None);
    let close = |a: Pixels, b: f32| (f32::from(a) - b).abs() < 0.5;
    let tile = opened.drawn(cx, "shell-pinned-tile");
    assert!(close(tile.size.width, 60.0), "{tile:?}");
    assert!(
        close(
            tile.size.height,
            ardia_theme::layout::sidebar::pinned_tile_height()
        ),
        "{tile:?}"
    );
    let live_row = opened.drawn(cx, &format!("tab-row:{first}"));
    let row = opened.drawn(cx, "shell-tab-row");
    assert!(
        close(row.size.height, f32::from(live_row.size.height)),
        "{row:?} matches {live_row:?}"
    );
    assert!(
        row.size.width > live_row.size.width * 0.5,
        "a row without a width fills its container: {row:?}"
    );
    let chip = opened.drawn(cx, "shell-strip-tab");
    assert!(close(chip.size.width, 150.0), "{chip:?}");
    assert!(
        close(
            chip.size.height,
            ardia_ui::sidebar::strip_layout::STRIP_HEIGHT
        ),
        "{chip:?}"
    );
    let folder = opened.drawn(cx, "shell-pinned-folder");
    assert!(close(folder.size.width, 60.0), "{folder:?}");
    assert!(
        close(folder.size.height, f32::from(tile.size.height)),
        "{folder:?}"
    );
    use ardia_theme::layout::sidebar::{GROUP_BORDER, GROUP_INSET};
    let row_height = f32::from(live_row.size.height);
    let header = opened.drawn(cx, "shell-tab-group-header");
    assert!(close(header.size.height, row_height), "{header:?}");
    let group = opened.drawn(cx, "shell-tab-group");
    assert!(
        close(
            group.size.height,
            GROUP_BORDER + GROUP_INSET + 2.0 * row_height
        ),
        "an open group holds its header and member row like the sidebar: {group:?}"
    );
    click(&opened, cx, "shell-tab-group-header");
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        cx.update(|cx| shell.update(cx, |view, cx| view.flush(SHELL_TIMEOUT, cx)));
        opened.settle(cx);
        let closed = opened
            .bounds(cx, "shell-tab-group")
            .is_some_and(|group| close(group.size.height, 2.0 * GROUP_BORDER + row_height));
        if closed {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "clicking the header asks the plugin to close the group"
        );
    }
    use ardia_ui::sidebar::hover_card;
    let card = opened.drawn(cx, "shell-tab-hover-card");
    assert!(close(card.size.width, hover_card::WIDTH), "{card:?}");
    let pin = opened.drawn(cx, "shell-tab-hover-card-action:pin");
    assert!(close(pin.size.height, hover_card::ACTION_HEIGHT), "{pin:?}");
    click(&opened, cx, "shell-tab-hover-card-action:sleep");
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        cx.update(|cx| shell.update(cx, |view, cx| view.flush(SHELL_TIMEOUT, cx)));
        opened.settle(cx);
        let grown = opened
            .bounds(cx, "shell-tab-hover-card")
            .is_some_and(|asleep| {
                f32::from(asleep.size.height) > f32::from(card.size.height) + 4.0
            });
        if grown {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pressing a card button hands its id to the plugin, which adds the sleeping note"
        );
    }
    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "shell-tab-row").is_none());
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

const CARD_FAVICON_SHELL: &str = r##"
import { TabHoverCard } from "ardia/widgets";
export default function Card(_props: any, _cx: any) {
  return (
    <div class="w-72 h-full flex flex-col">
      <TabHoverCard url="https://maps.example/" title="Maps" favicon="https://icons.example/maps.png" />
    </div>
  );
}
"##;

#[gpui::test]
fn a_plugin_hover_card_asks_the_plugin_image_loader_for_its_favicon(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let asked = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let loader: ardia_shell::ImageLoader = {
        let asked = Arc::clone(&asked);
        Arc::new(move |kind| {
            if let ardia_shell::ImageKind::Uri(uri) = kind {
                asked.lock().expect("the asked list").push(uri.to_string());
            }
            None
        })
    };
    let source = MemorySource::new();
    source.insert("card.tsx", CARD_FAVICON_SHELL);
    let runtime = ShellRuntime::spawn(
        RuntimeConfig::memory(source)
            .widgets(Arc::new(ardia_widgets()))
            .image_loader(loader),
    )
    .expect("the shell runtime starts");
    let shell = cx.update(|cx| {
        cx.new(|cx| ShellView::manual(runtime.clone(), MountSpec::new("card.tsx"), cx))
    });
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "card",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        cx.update(|cx| shell.update(cx, |view, cx| view.flush(SHELL_TIMEOUT, cx)));
        opened.settle(cx);
        if opened.bounds(cx, "shell-tab-hover-card").is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the hover card never rendered");
    }
    let failure = cx.read(|cx| shell.read(cx).failure().map(|f| f.error.message.clone()));
    assert_eq!(failure, None);
    assert!(
        asked
            .lock()
            .expect("the asked list")
            .iter()
            .any(|uri| uri == "https://icons.example/maps.png"),
        "the card loads its remote favicon through the plugin's image loader: {:?}",
        asked.lock().expect("the asked list")
    );
    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

const LIST_SHELL: &str = r##"
import { VirtualList } from "ardia/widgets";
export default function Lists(_props: any, _cx: any) {
  return (
    <div class="h-24 w-48"><VirtualList items={["one", "two", "three"]} /></div>
  );
}
"##;

#[gpui::test]
fn two_shell_runtimes_keep_separate_list_memory_and_closing_a_shell_forgets_its_own(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let mount = |cx: &mut TestAppContext, slot: SlotId, owner: &'static str| {
        let source = MemorySource::new();
        source.insert("lists.tsx", LIST_SHELL);
        let runtime =
            ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
                .expect("the shell runtime starts");
        let shell = cx.update(|cx| {
            cx.new(|cx| ShellView::manual(runtime.clone(), MountSpec::new("lists.tsx"), cx))
        });
        let handle = cx.update(|cx| {
            chrome_slots::register(
                view_contribution(owner, slot, Composition::Append, shell.clone().into()),
                cx,
            )
        });
        let deadline = Instant::now() + SHELL_TIMEOUT;
        loop {
            let live = cx.update(|cx| {
                shell.update(cx, |view, cx| {
                    view.flush(SHELL_TIMEOUT, cx);
                    view.snapshot().is_some() || view.failure().is_some()
                })
            });
            opened.settle(cx);
            if live {
                break;
            }
            assert!(Instant::now() < deadline, "the shell view never rendered");
        }
        (runtime, handle)
    };
    let remembered = || ardia_ui::primitives::virtual_list::remembered_with_prefix("shell-list:");
    assert!(remembered().is_empty());
    let (first_runtime, first) = mount(cx, SlotId::WindowRoot, "lists-a");
    let (second_runtime, second) = mount(cx, SlotId::WindowRoot, "lists-b");
    let both = remembered();
    assert_eq!(
        both.len(),
        2,
        "views numbered alike in two runtimes never share a list: {both:?}"
    );
    cx.update(|cx| assert!(first.dispose(cx)));
    opened.settle(cx);
    let left = remembered();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(both.contains(&left[0]));
    cx.update(|cx| assert!(second.dispose(cx)));
    opened.settle(cx);
    assert!(remembered().is_empty(), "a closed shell forgets its list");
    assert!(first_runtime.shutdown(SHELL_TIMEOUT));
    assert!(second_runtime.shutdown(SHELL_TIMEOUT));
}

const DOCUMENT_SHELL: &str = r##"
import { ScrollView, Icon, Canvas } from "ardia/widgets";
const log = (name: string) => (event: any) => console.log({name, event});
export default function Document() {
  return <div class="size-full" onKeyDown={log("key")} onScroll={log("scroll")} onPinch={log("outerPinch")}>
    <ScrollView direction="both" scrollNonce={1} scrollLeft={12} scrollTop={20}
      onViewport={log("viewport")} onWheel={log("wheel")} onPinch={log("pinch")}>
      <div class="w-[3000px] h-[4000px]">
        <Canvas class="w-[200px] h-[200px]" onClick={log("click")} onPointerDown={log("down")}
          onPointerMove={log("move")} onPointerUp={log("up")} />
        <Icon name="Search" size={100} color="accent" />
      </div>
    </ScrollView>
  </div>;
}
"##;

#[gpui::test]
fn document_shell_routes_viewport_gestures_drag_and_keyboard_input(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let page = opened.drawn(cx, "page");
    let source = MemorySource::new();
    source.insert("document.tsx", DOCUMENT_SHELL);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .unwrap();
    let shell = cx.update(|cx| {
        cx.new(|cx| ShellView::manual(runtime.clone(), MountSpec::new("document.tsx"), cx))
    });
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "document",
                SlotId::ContentRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    cx.update(|cx| {
        shell.update(cx, |view, cx| {
            assert!(view.flush(SHELL_TIMEOUT, cx));
            assert!(view.snapshot().is_some(), "{:?}", view.failure());
        })
    });
    opened.settle(cx);
    let events = |name: &str| {
        assert!(runtime.barrier(SHELL_TIMEOUT));
        runtime
            .diagnostics()
            .console()
            .into_iter()
            .map(|line| serde_json::from_str::<serde_json::Value>(&line.message).unwrap())
            .filter(|line| line["name"] == name)
            .map(|mut line| line["event"].take())
            .collect::<Vec<_>>()
    };
    let last = |name: &str| {
        events(name)
            .pop()
            .unwrap_or_else(|| panic!("missing {name}: {:?}", runtime.diagnostics().console()))
    };
    let viewport = opened.drawn(cx, "shell-scroll-view");
    assert_eq!(viewport, page);
    assert_eq!(opened.drawn(cx, "shell-icon").size.height, px(64.0));
    assert_eq!(events("viewport").len(), 1);
    let initial = last("viewport");
    assert_eq!(initial["scrollLeft"], 12.0);
    assert_eq!(initial["scrollTop"], 20.0);
    assert_eq!(initial["contentHeight"], 4000.0);
    assert_eq!(initial["contentWidth"], 3000.0);
    assert_eq!(initial["viewportWidth"], f32::from(page.size.width));
    assert_eq!(initial["viewportHeight"], f32::from(page.size.height));
    assert!(initial["scaleFactor"].as_f64().unwrap() > 0.0);

    let position = viewport.origin + point(px(60.0), px(70.0));
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let mut visual = opened.visual(cx);
    visual.simulate_click(position, shift);
    visual.simulate_keystrokes("j");
    assert_eq!(last("key")["key"], "j");
    assert_eq!(last("click")["x"], 72.0);
    assert_eq!(last("click")["y"], 90.0);
    assert_eq!(last("click")["pressed"], false);
    assert_eq!(last("click")["modifiers"]["shift"], true);
    visual.simulate_mouse_down(position, gpui::MouseButton::Left, shift);
    opened.redraw(cx);
    let outside = position + point(px(220.0), px(0.0));
    visual.simulate_mouse_move(outside, gpui::MouseButton::Left, shift);
    visual.simulate_mouse_up(outside, gpui::MouseButton::Left, shift);
    for name in ["down", "move", "up"] {
        let event = last(name);
        assert_eq!(event["modifiers"]["shift"], true);
        assert_eq!(event["button"], "left");
        assert_eq!(event["clickCount"], 1);
        assert_eq!(event["pressed"], name != "up");
        assert_eq!(event["x"], if name == "down" { 72.0 } else { 292.0 });
    }
    visual.simulate_event(gpui::PinchEvent {
        position,
        delta: 0.25,
        modifiers: shift,
        phase: gpui::TouchPhase::Started,
        ..Default::default()
    });
    for name in ["pinch", "outerPinch"] {
        let event = last(name);
        assert_eq!(event["phase"], "started");
        assert_eq!(event["delta"], 0.25);
        assert_eq!(event["modifiers"]["shift"], true);
    }
    assert_eq!(last("pinch")["localX"], 60.0);
    let wheel = |modifiers| gpui::ScrollEvent {
        position,
        modifiers,
        delta: gpui::ScrollDelta::Pixels(point(px(-4.0), px(-8.0))),
        ..Default::default()
    };
    for modifiers in [
        Modifiers {
            control: true,
            ..Default::default()
        },
        Modifiers {
            platform: true,
            ..Default::default()
        },
    ] {
        visual.simulate_event(wheel(modifiers));
        opened.redraw(cx);
        assert_eq!(last("wheel")["localY"], 70.0);
        assert_eq!(events("viewport").len(), 1);
        assert!(events("scroll").is_empty());
    }
    visual.simulate_event(wheel(shift));
    opened.redraw(cx);
    assert_eq!(last("scroll")["modifiers"]["shift"], true);
    assert_eq!(last("viewport")["scrollTop"], 28.0);
    assert_eq!(last("viewport")["scrollLeft"], 16.0);
    cx.update(|cx| assert!(root.dispose(cx)));
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

#[test]
fn generated_types_declare_every_ardia_widget() {
    let dts = ardia_shell::generate_dts(&[], &ardia_widgets(), &ThemePalette::default());
    for widget in ardia_shell::STANDARD_WIDGETS {
        assert!(
            dts.contains(&format!("export function {widget}(props:")),
            "{widget} is missing from ardia-shell.d.ts"
        );
    }
    assert!(dts.contains("scrollNonce?: number"));
    assert!(dts.contains("onViewport?: Handler<{ scrollTop: number;"));
    assert!(dts.contains("onPinch?: Handler<PinchPayload>"));
    assert!(dts.contains("onWheel?: Handler<ScrollPayload &"));
    assert!(dts.contains("onClick?: Handler<CanvasPointerPayload>"));
    assert!(dts.contains("tabId: string"));
    assert!(dts.contains("onChange?: Handler<string>"));
    assert!(dts.contains("edge: \"left\" | \"right\" | \"top\" | \"bottom\""));
    assert!(dts.contains("unreadCount?: number"));
    assert!(dts.contains("depth?: number"));
    assert!(dts.contains("onToggle?: Handler<boolean>"));
    assert!(dts.contains("members?: Array<{ url?: string;"));
    assert!(dts.contains("onAction?: Handler<string>"));
    assert!(dts.contains("homeUrl?: string | null"));
}

fn feed(
    registry: &mut PluginKeymapRegistry,
    keys: &str,
    contexts: &[&str],
    at: Instant,
) -> Vec<KeyOutcome> {
    keys.split_whitespace()
        .flat_map(|key| registry.feed(Stroke::parse(key).expect(key), contexts, at))
        .collect()
}

fn ran(owner: &str, command: &str) -> KeyOutcome {
    KeyOutcome::Run {
        owner: owner.to_owned(),
        command: command.to_owned(),
    }
}

#[test]
fn layered_plugin_chords_resolve_report_conflicts_and_never_shadow_recovery() {
    let mut keys = PluginKeymapRegistry::with_timeout(Duration::from_millis(500));
    let at = Instant::now();
    let _goto = keys
        .register(PluginBinding::new("vim", "goto-tab", "g t").unwrap())
        .unwrap();
    let _go = keys
        .register(PluginBinding::new("vim", "go", "g").unwrap())
        .unwrap();
    let _find = keys
        .register(
            PluginBinding::new("finder", "find", "space f")
                .unwrap()
                .when("BrowserWindow && !TextInput")
                .unwrap(),
        )
        .unwrap();
    let _palette_a = keys
        .register(PluginBinding::new("a", "palette", "cmd+shift+a").unwrap())
        .unwrap();
    let _palette_b = keys
        .register(
            PluginBinding::new("b", "palette", "cmd-shift-a")
                .unwrap()
                .layer(KeyLayer::PluginOverride),
        )
        .unwrap();

    assert_eq!(
        feed(&mut keys, "g t", &["BrowserWindow"], at),
        vec![KeyOutcome::Pending, ran("vim", "goto-tab")]
    );
    assert_eq!(feed(&mut keys, "g", &[], at), vec![KeyOutcome::Pending]);
    assert_eq!(
        keys.tick(at + Duration::from_millis(600)),
        Some(ran("vim", "go")),
        "a lone prefix fires its own binding when the chord times out"
    );
    assert_eq!(
        feed(&mut keys, "space f", &["BrowserWindow"], at),
        vec![KeyOutcome::Pending, ran("finder", "find")]
    );
    assert_eq!(
        feed(&mut keys, "space f", &["BrowserWindow", "TextInput"], at),
        vec![KeyOutcome::Unmatched, KeyOutcome::Unmatched],
        "when-scoped bindings stay out of text fields"
    );
    assert_eq!(
        feed(&mut keys, "cmd+shift+a", &[], at),
        vec![ran("b", "palette")],
        "a higher layer wins"
    );

    let conflicts = keys.conflicts();
    let exact = conflicts
        .iter()
        .find(|conflict| !conflict.prefix)
        .expect("the palette clash is reported");
    assert_eq!(exact.winner, ("b".to_owned(), "palette".to_owned()));
    assert_eq!(exact.shadowed, vec![("a".to_owned(), "palette".to_owned())]);
    assert!(
        conflicts
            .iter()
            .any(|conflict| conflict.prefix && conflict.keys == "g"),
        "{conflicts:?}"
    );

    assert_eq!(
        keys.register(PluginBinding::new("evil", "trap", &safe_mode_stroke().to_string()).unwrap()),
        Err(KeymapError::Reserved(ReservedKey::SafeMode))
    );
    let _escape = keys
        .register(PluginBinding::new("vim", "normal-mode", "escape").unwrap())
        .unwrap();
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![ran("vim", "normal-mode")]
    );
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![ran("vim", "normal-mode")]
    );
    assert_eq!(
        feed(&mut keys, "escape", &[], at),
        vec![KeyOutcome::Reserved(ReservedKey::EscapeRecovery)],
        "three escapes always reach native recovery"
    );
    assert_eq!(feed(&mut keys, "g", &[], at), vec![KeyOutcome::Pending]);
    assert_eq!(
        keys.feed(safe_mode_stroke(), &[], at),
        vec![KeyOutcome::Reserved(ReservedKey::SafeMode)]
    );
    assert!(keys.pending().is_empty());
    assert_eq!(keys.unregister_owner("vim"), 3);
}

fn key_down(keys: &'static str) -> gpui::KeyDownEvent {
    gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(keys).expect("a keystroke"),
        is_held: false,
        prefer_character_input: false,
    }
}

fn frame_wrap(
    selector: &'static str,
) -> impl Fn(&chrome_slots::SlotContext<'_>, Option<AnyElement>) -> AnyElement {
    move |_, inner| {
        div()
            .debug_selector(move || selector.to_owned())
            .size_full()
            .relative()
            .children(inner)
            .into_any_element()
    }
}

fn page_center(opened: &Opened, cx: &mut TestAppContext) -> gpui::Point<Pixels> {
    let page = opened
        .handle
        .read_with(cx, |view, _| view.chrome_layout().expect("a layout").page())
        .expect("the window is open");
    point(px(page.x + page.w / 2.0), px(page.y + page.h / 2.0))
}

#[gpui::test]
fn a_plugin_chord_reaches_its_plugin_while_a_native_page_holds_keyboard_focus(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first, Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let fired: Arc<parking_lot::Mutex<Vec<(String, String)>>> = Arc::default();
    let seen = Arc::clone(&fired);
    cx.update(|cx| {
        ardia_ui::keybindings::plugins::set_command_sink(
            Some(std::rc::Rc::new(
                move |owner: &str, command: &str, _: &mut gpui::App| {
                    seen.lock().push((owner.to_owned(), command.to_owned()));
                    true
                },
            )),
            cx,
        );
        let registry = cx.default_global::<PluginKeymapRegistry>();
        for keys in ["mod-alt-y", "ctrl-alt-s"] {
            let _bound = registry
                .register(
                    PluginBinding::new("plugin:youtube-summary", "youtube-summary.active", keys)
                        .expect("a plugin chord"),
                )
                .expect("the chord binds");
        }
    });
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let center = page_center(&opened, cx);
    let page = cx
        .hit_test_native_view(window, center)
        .expect("the page's native view is under the page");
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();

    for keys in [crate::common::primary_keys::ALT_Y, "ctrl-alt-s"] {
        assert!(
            cx.simulate_key_down_before_native_view(window, key_down(keys)),
            "{keys} is taken before the focused page sees it"
        );
    }
    assert!(
        !cx.simulate_key_down_before_native_view(window, key_down("ctrl-alt-q")),
        "a chord no plugin bound stays with the page"
    );
    assert!(
        !cx.simulate_key_down_before_native_view(window, key_down("y")),
        "typing stays with the page"
    );
    cx.run_until_parked();
    assert_eq!(
        *fired.lock(),
        vec![
            (
                "plugin:youtube-summary".to_owned(),
                "youtube-summary.active".to_owned()
            );
            2
        ]
    );

    cx.update(|cx| {
        cx.global_mut::<PluginKeymapRegistry>()
            .unregister_owner("plugin:youtube-summary")
    });
    assert!(
        !cx.simulate_key_down_before_native_view(window, key_down("ctrl-alt-s")),
        "a released chord goes back to the page"
    );
    assert_eq!(fired.lock().len(), 2);
}

#[gpui::test]
fn a_key_after_a_finished_plugin_prefix_stays_with_the_focused_page(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first, Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let fired: Arc<parking_lot::Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&fired);
    cx.update(|cx| {
        ardia_ui::keybindings::plugins::set_command_sink(
            Some(std::rc::Rc::new(
                move |_: &str, command: &str, _: &mut gpui::App| {
                    seen.lock().push(command.to_owned());
                    true
                },
            )),
            cx,
        );
        let registry = cx.default_global::<PluginKeymapRegistry>();
        for (command, keys) in [("demo.go", "ctrl-alt-g"), ("demo.go-to", "ctrl-alt-g t")] {
            let _bound = registry
                .register(PluginBinding::new("plugin:demo", command, keys).expect("a chord"))
                .expect("the chord binds");
        }
    });
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let center = page_center(&opened, cx);
    let page = cx
        .hit_test_native_view(window, center)
        .expect("the page's native view is under the page");
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();

    assert!(
        cx.simulate_key_down_before_native_view(window, key_down("ctrl-alt-g")),
        "the first key of a longer chord waits"
    );
    assert!(
        !cx.simulate_key_down_before_native_view(window, key_down("x")),
        "a key that ends the chord without matching goes to the page"
    );
    assert_eq!(
        *fired.lock(),
        vec!["demo.go".to_owned()],
        "the finished prefix still runs"
    );
    assert!(cx.simulate_key_down_before_native_view(window, key_down("ctrl-alt-g")));
    opened
        .handle
        .update(cx, |_, window, cx| {
            window.dispatch_event(gpui::PlatformInput::KeySequenceInterrupted, cx);
            assert!(cx.global::<PluginKeymapRegistry>().pending().is_empty());
        })
        .expect("the window is open");
    assert!(
        !cx.simulate_key_down_before_native_view(window, key_down("t")),
        "typing in the editor broke the chord"
    );
    assert_eq!(fired.lock().len(), 1, "the cancelled prefix never runs");
    cx.update(|cx| {
        cx.global_mut::<PluginKeymapRegistry>()
            .unregister_owner("plugin:demo")
    });
}

#[gpui::test]
fn safe_mode_recovers_while_a_native_page_holds_keyboard_focus(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first, Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let wrap = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "frame",
                SlotId::WindowRoot,
                Composition::Wrap,
                frame_wrap("plugin-frame"),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let me = opened.gpui_window();
    assert!(opened.bounds(cx, "plugin-frame").is_some());
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let center = page_center(&opened, cx);
    let page = cx
        .hit_test_native_view(window, center)
        .expect("the page's native view is under the page");
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();

    assert!(
        cx.simulate_key_down_before_native_view(
            window,
            key_down(ardia_ui::keybindings::SAFE_MODE_KEYS)
        ),
        "Ardia takes the Safe Mode chord before the focused page sees it"
    );
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-frame").is_none());
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::WindowRoot, cx)));
    assert_eq!(owner_of(cx, PAGE_A), Some(me), "the stock page stays");

    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::WindowRoot, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-frame").is_some());
    let page_escape = |cx: &mut TestAppContext| {
        assert!(
            !cx.simulate_key_down_before_native_view(window, key_down("escape")),
            "a plain Escape stays with the page"
        );
        opened
            .handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(
                    ardia_ui::keybindings::action_for(ardia_ui::keybindings::PAGE_ESCAPE_COMMAND),
                    cx,
                )
            })
            .expect("the window is open");
        cx.run_until_parked();
    };
    page_escape(cx);
    page_escape(cx);
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "plugin-frame").is_some(),
        "two Escapes the page left unclaimed are not yet a recovery"
    );
    page_escape(cx);
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "plugin-frame").is_none(),
        "a third Escape the page left unclaimed recovers stock chrome"
    );
    cx.update(|cx| {
        chrome_slots::set_muted(SlotId::WindowRoot, false, cx);
        assert!(wrap.dispose(cx));
    });
}

struct WrapFrame;

impl Render for WrapFrame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "wrap-frame".to_owned())
            .size_full()
            .relative()
            .child(native_slot(None))
    }
}

#[gpui::test]
fn window_root_wrap_prepend_append_and_replace_compose_around_the_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let icon = format!("tab-icon:{first}");
    let stock_icon = opened.drawn(cx, &icon);
    let stock_card = opened.card(cx);
    let frame = cx.update(|cx| cx.new(|_| WrapFrame));
    let mut handles = cx.update(|cx| {
        vec![
            chrome_slots::register(
                view_contribution(
                    "wrapper",
                    SlotId::WindowRoot,
                    Composition::Wrap,
                    frame.into(),
                ),
                cx,
            ),
            chrome_slots::register(
                Contribution::new(
                    "behind",
                    SlotId::WindowRoot,
                    Composition::Prepend,
                    |_, inner| {
                        assert!(inner.is_none());
                        div()
                            .debug_selector(|| "root-behind".to_owned())
                            .size_full()
                            .into_any_element()
                    },
                ),
                cx,
            ),
            chrome_slots::register(
                Contribution::new("hud", SlotId::WindowRoot, Composition::Append, |_, _| {
                    div()
                        .debug_selector(|| "root-hud".to_owned())
                        .absolute()
                        .top_0()
                        .right_0()
                        .size(px(30.0))
                        .into_any_element()
                }),
                cx,
            ),
        ]
    });
    opened.settle(cx);
    let wrapped = opened.drawn(cx, "wrap-frame");
    let inside = opened.drawn(cx, &icon);
    assert_eq!(
        inside, stock_icon,
        "a full-size Wrap leaves the chrome in place"
    );
    assert!(wrapped.contains(&inside.center()));
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "the wrapped stock chrome keeps its page"
    );
    assert_eq!(opened.card(cx), stock_card);
    let behind = opened.drawn(cx, "root-behind");
    let hud = opened.drawn(cx, "root-hud");
    assert!(
        behind.contains(&inside.center()),
        "a prepended layer spans the window"
    );
    assert!(hud.size.width == px(30.0) && hud.right() >= wrapped.right() - px(1.0));

    handles.push(cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("zen", SlotId::WindowRoot, Composition::Replace, |_, _| {
                div()
                    .debug_selector(|| "zen-root".to_owned())
                    .size_full()
                    .into_any_element()
            }),
            cx,
        )
    }));
    opened.settle(cx);
    let zen = opened.drawn(cx, "zen-root");
    let wrapped = opened.drawn(cx, "wrap-frame");
    assert!(wrapped.contains(&zen.center()));
    assert!(
        opened.bounds(cx, &icon).is_none(),
        "Replace drops the stock chrome"
    );
    assert_eq!(owner_of(cx, PAGE_A), None);

    opened
        .visual(cx)
        .simulate_keystrokes(ardia_ui::keybindings::SAFE_MODE_KEYS);
    opened.settle(cx);
    for gone in ["zen-root", "wrap-frame", "root-behind", "root-hud"] {
        assert!(opened.bounds(cx, gone).is_none(), "Safe Mode hides {gone}");
    }
    assert_eq!(opened.bounds(cx, &icon), Some(stock_icon));
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    cx.update(|cx| {
        chrome_slots::set_muted(SlotId::WindowRoot, false, cx);
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "window-root-layer").is_none());
    assert_eq!(opened.bounds(cx, &icon), Some(stock_icon));
}

struct Toggle {
    tab: TabId,
    show: bool,
}

impl Render for Toggle {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(200.0))
            .h(px(200.0))
            .children(self.show.then(|| tab_viewport(self.tab.clone())))
    }
}

#[gpui::test]
fn an_idle_plugin_dropping_a_viewport_releases_the_page_and_remounts_with_a_fresh_focus_watch(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let toggle = cx.update(|cx| {
        cx.new(|_| Toggle {
            tab: second.clone(),
            show: true,
        })
    });
    let handle = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "p",
                SlotId::WindowRoot,
                Composition::Append,
                toggle.clone().into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let watched = second.clone();
    let watches = |cx: &mut TestAppContext| {
        opened
            .handle
            .read_with(cx, |view, cx| view.watches_page_focus(&watched, cx))
            .expect("the window is open")
    };
    let keeps_a_watch = |cx: &mut TestAppContext| {
        opened
            .handle
            .read_with(cx, |view, _| view.keeps_a_page_focus_watch(&watched))
            .expect("the window is open")
    };
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert!(watches(cx));
    assert_eq!(opened.host.mounted_viewports(&opened.window), vec![second]);

    cx.update(|cx| {
        toggle.update(cx, |toggle, cx| {
            toggle.show = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(
        owner_of(cx, PAGE_B),
        None,
        "the page is released without another render from Ardia"
    );
    assert!(!watches(cx), "releasing the page drops its focus watch");
    assert!(
        !keeps_a_watch(cx),
        "no focus watch outlives the released page"
    );
    assert!(opened.host.mounted_viewports(&opened.window).is_empty());
    assert!(opened.report(cx).mounted.is_empty());

    cx.update(|cx| {
        toggle.update(cx, |toggle, cx| {
            toggle.show = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    opened.settle(cx);
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert!(watches(cx), "a remounted page watches its new focus handle");
    assert!(keeps_a_watch(cx), "the remounted page keeps its new watch");
    assert_eq!(opened.active(), first, "mounting never activates the tab");
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn the_stock_page_is_reserved_even_without_a_native_view(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    opened.settle(cx);
    let tab = first.clone();
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "thief",
                SlotId::WindowRoot,
                Composition::Append,
                move |_, _| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(120.0))
                        .child(tab_viewport(tab.clone()))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(
        opened
            .bounds(cx, &format!("tab-viewport-duplicate:{first}"))
            .is_some(),
        "the stock page is reserved whether or not it has a native view"
    );
    let report = opened.report(cx);
    assert!(
        report.mounted.is_empty() && report.duplicates > 0,
        "{report:?}"
    );
    let slots = opened.host.measured_page_slots();
    assert_eq!(
        slots.iter().filter(|(tab, _)| *tab == first).count(),
        1,
        "only the stock page publishes a frame for the tab: {slots:?}"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn content_overlay_surfaces_cut_page_holes_on_their_own(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&first).is_empty());
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "overlay",
                SlotId::ContentOverlay,
                Composition::Append,
                |_, _| {
                    div()
                        .debug_selector(|| "overlay-card".to_owned())
                        .absolute()
                        .top(px(20.0))
                        .left(px(30.0))
                        .w(px(120.0))
                        .h(px(60.0))
                        .bg(gpui::red())
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let card = opened.drawn(cx, "overlay-card");
    let scale = opened
        .handle
        .update(cx, |_, window, _| window.scale_factor())
        .expect("the window is open") as f64;
    let holes = opened.host.measured_page_holes_for(&first);
    let page = opened
        .handle
        .read_with(cx, |view, _| view.chrome_layout().expect("a layout").page())
        .expect("the window is open");
    assert!(
        holes.iter().any(|hole| {
            (hole.frame.x - f64::from(f32::from(card.left())) * scale).abs() <= 1.0
                && (hole.frame.width - 120.0 * scale).abs() <= 2.0
                && (hole.frame.height - 60.0 * scale).abs() <= 2.0
        }),
        "the overlay cuts a hole of its own size: {holes:?} {card:?}"
    );
    assert!(
        holes
            .iter()
            .all(|hole| hole.frame.width < f64::from(page.w) * scale),
        "the hole never covers the whole page: {holes:?}"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&first).is_empty());
}

#[gpui::test]
fn a_full_size_overlay_wrapper_cuts_holes_only_under_its_badges(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let first = opened.active();
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let badge = |selector: &'static str| {
        div()
            .debug_selector(move || selector.to_owned())
            .absolute()
            .w(px(40.0))
            .h(px(24.0))
            .rounded(px(6.0))
            .bg(gpui::red())
    };
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "badges",
                SlotId::ContentOverlay,
                Composition::Append,
                move |_, _| {
                    div()
                        .size_full()
                        .relative()
                        .child(badge("badge-one").top(px(10.0)).left(px(10.0)))
                        .child(badge("badge-two").bottom(px(10.0)).right(px(10.0)))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let one = opened.drawn(cx, "badge-one");
    let two = opened.drawn(cx, "badge-two");
    let scale = opened
        .handle
        .update(cx, |_, window, _| window.scale_factor())
        .expect("the window is open") as f64;
    let holes = opened.host.measured_page_holes_for(&first);
    let covers = |hole: &ardia_engine::PageHole, at: Bounds<Pixels>| {
        (hole.frame.x - f64::from(f32::from(at.left())) * scale).abs() <= 1.0
            && (hole.frame.y - f64::from(f32::from(at.top())) * scale).abs() <= 1.0
            && (hole.frame.width - 40.0 * scale).abs() <= 2.0
            && (hole.frame.height - 24.0 * scale).abs() <= 2.0
    };
    assert_eq!(holes.len(), 2, "one hole per badge: {holes:?}");
    assert!(
        holes.iter().any(|hole| covers(hole, one)),
        "{holes:?} {one:?}"
    );
    assert!(
        holes.iter().any(|hole| covers(hole, two)),
        "{holes:?} {two:?}"
    );
    let between = point(
        (one.right() + two.left()) / 2.0,
        (one.bottom() + two.top()) / 2.0,
    );
    let (x, y) = (
        f64::from(f32::from(between.x)) * scale,
        f64::from(f32::from(between.y)) * scale,
    );
    assert!(
        holes.iter().all(|hole| {
            x < hole.frame.x
                || x > hole.frame.x + hole.frame.width
                || y < hole.frame.y
                || y > hole.frame.y + hole.frame.height
        }),
        "the page between the badges stays uncovered: {holes:?}"
    );
    let window: gpui::AnyWindowHandle = opened.handle.into();
    assert!(
        cx.hit_test_native_view(window, between).is_some(),
        "a click between the badges reaches the page"
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&first).is_empty());
}

#[gpui::test]
fn a_dock_panel_moved_from_right_to_bottom_renders_in_the_bottom_rail(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    let (_, notes) = panel(cx, DockEdge::Right, "notes");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-tab-right-chat").is_some());
    assert!(opened.bounds(cx, "dock-rail-bottom").is_none());
    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::MovePanel {
                panel: "chat".into(),
                edge: DockEdge::Bottom,
                index: 0,
            },
        },
    );
    opened.settle(cx);
    let bottom = opened.drawn(cx, "dock-rail-bottom");
    assert!(opened.bounds(cx, "dock-tab-bottom-chat").is_some());
    assert!(opened.bounds(cx, "dock-tab-right-chat").is_none());
    let body = opened.drawn(cx, "panel:chat");
    assert!(bottom.contains(&body.center()), "{bottom:?} {body:?}");
    assert!(
        opened.bounds(cx, "dock-tab-right-notes").is_some(),
        "the panel left behind stays on the right"
    );
    cx.update(|cx| {
        assert!(chat.dispose(cx));
        assert!(notes.dispose(cx));
    });
}

#[gpui::test]
fn moving_the_last_panel_off_an_edge_leaves_no_blank_rail_and_a_removed_panel_stays_gone(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let stock = opened.card(cx);
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_some());
    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::MovePanel {
                panel: "chat".into(),
                edge: DockEdge::Bottom,
                index: 0,
            },
        },
    );
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "dock-rail-right").is_none(),
        "the right edge has nothing left to show"
    );
    assert!(opened.bounds(cx, "dock-rail-bottom").is_some());
    let moved = opened.card(cx);
    assert_eq!(
        (moved.x, moved.w),
        (stock.x, stock.w),
        "no blank right rail keeps its room"
    );
    assert!(moved.h < stock.h, "the bottom rail takes the room");

    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::RemovePanel {
                edge: DockEdge::Bottom,
                panel: "chat".into(),
            },
        },
    );
    opened.settle(cx);
    for edge in DockEdge::ALL {
        assert!(
            opened
                .bounds(cx, &format!("dock-rail-{}", edge.as_str()))
                .is_none(),
            "a removed panel shows on no edge, {edge:?} included"
        );
    }
    assert!(opened.bounds(cx, "panel:chat").is_none());
    assert_eq!(
        opened.card(cx),
        stock,
        "a removed panel gives its room back"
    );
    opened.redraw(cx);
    assert!(
        opened.bounds(cx, "dock-rail-right").is_none(),
        "a removed panel never falls back to its home edge"
    );

    opened.act(
        cx,
        Action::Dock {
            window: opened.window.clone(),
            op: DockOp::Activate {
                edge: DockEdge::Left,
                panel: "chat".into(),
            },
        },
    );
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-tab-left-chat").is_some());
    cx.update(|cx| assert!(chat.dispose(cx)));
}

#[gpui::test]
fn safe_mode_hides_dock_panels_and_unmuting_brings_them_back(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let stock = opened.card(cx);
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_some());
    opened
        .visual(cx)
        .simulate_keystrokes(ardia_ui::keybindings::SAFE_MODE_KEYS);
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_none());
    assert!(cx.read(|cx| chrome_slots::is_muted(SlotId::DockRight, cx)));
    assert_eq!(opened.card(cx), stock, "a muted dock gives its room back");
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::DockRight, false, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "dock-rail-right").is_some());
    assert!(opened.bounds(cx, "panel:chat").is_some());
    cx.update(|cx| assert!(chat.dispose(cx)));
}

#[gpui::test]
fn dock_slot_contributions_draw_without_registered_panels(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let stock = opened.card(cx);
    let contrib = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "slot-dock",
                SlotId::DockRight,
                Composition::Replace,
                |_, _| {
                    div()
                        .debug_selector(|| "custom-dock-slot".to_owned())
                        .size_full()
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "custom-dock-slot").is_some());
    assert!(opened.card(cx).w < stock.w);
    cx.update(|cx| assert!(contrib.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "custom-dock-slot").is_none());
    assert_eq!(opened.card(cx), stock);
}

#[gpui::test]
fn tab_viewport_renders_internal_and_new_tab_pages_in_replaced_root(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let bookmarks = opened.new_tab(cx, "ardia://bookmarks");
    let ntp = opened.new_tab(cx, "ardia://newtab");
    opened.settle(cx);
    let left = bookmarks.clone();
    let right = ntp.clone();
    let replace = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "tiler",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .flex()
                        .flex_row()
                        .size_full()
                        .child(div().flex_1().h_full().child(tab_viewport(left.clone())))
                        .child(div().flex_1().h_full().child(tab_viewport(right.clone())))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let report = opened
        .handle
        .read_with(cx, |view, _| view.viewport_report())
        .expect("the window is open");
    assert_eq!(report.mounted, vec![bookmarks.clone(), ntp.clone()]);
    assert_eq!(report.live, vec![bookmarks, ntp]);
    assert!(opened.bounds(cx, "bookmarks-page").is_some());
    cx.update(|cx| assert!(replace.dispose(cx)));
}

const SUBMIT_CLEAR: &str = r##"
import { TextInput } from "ardia/widgets";
export default function Composer(_props: any, cx: any) {
  const [draft, setDraft] = cx.useState("");
  const [sent, setSent] = cx.useState("");
  return (
    <div class="flex flex-col size-full">
      <TextInput
        placeholder="Ask"
        value={draft}
        onChange={(value: string) => setDraft(value)}
        onSubmit={(value: string) => {
          setSent(value);
          setDraft("");
        }}
      />
      {sent ? <div class="h-6">{sent}</div> : null}
    </div>
  );
}
"##;

#[gpui::test]
fn text_input_widget_clears_when_submit_resets_controlled_value_while_focused(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let source = MemorySource::new();
    source.insert("composer.tsx", SUBMIT_CLEAR);
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(ardia_widgets())))
            .expect("the shell runtime starts");
    let spec = MountSpec::new("composer.tsx");
    let shell = cx.update(|cx| cx.new(|cx| ShellView::manual(runtime.clone(), spec, cx)));
    let root = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "composer",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let pump_shell = |cx: &mut TestAppContext| {
        let deadline = Instant::now() + SHELL_TIMEOUT;
        loop {
            let live = cx.update(|cx| {
                shell.update(cx, |view, cx| {
                    view.flush(SHELL_TIMEOUT, cx);
                    view.snapshot().is_some() || view.failure().is_some()
                })
            });
            opened.settle(cx);
            if live {
                break;
            }
            assert!(Instant::now() < deadline, "the shell view never rendered");
        }
    };
    pump_shell(cx);
    let field = opened.drawn(cx, "shell-text-input");
    opened.visual(cx).simulate_mouse_down(
        field.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    opened.visual(cx).simulate_mouse_up(
        field.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    opened.visual(cx).simulate_input("hi");
    pump_shell(cx);
    opened.visual(cx).simulate_keystrokes("enter");
    pump_shell(cx);
    opened.visual(cx).simulate_input("x");
    pump_shell(cx);
    let second_sent = cx.update(|cx| {
        shell.update(cx, |view, cx| {
            view.flush(SHELL_TIMEOUT, cx);
            view.snapshot().map(|snap| format!("{snap:?}"))
        })
    });
    opened.visual(cx).simulate_keystrokes("enter");
    pump_shell(cx);
    let after = cx
        .read(|cx| shell.read(cx).snapshot().map(|snap| format!("{snap:?}")))
        .expect("snapshot exists");
    assert!(
        after.contains("\"x\"") && !after.contains("\"hix\""),
        "second submit saw only the new text after reset: before={second_sent:?} after={after}"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
    assert!(runtime.shutdown(SHELL_TIMEOUT));
}

fn replace_root(
    cx: &mut TestAppContext,
    owner: &'static str,
    render: impl Fn(Option<AnyElement>) -> AnyElement + 'static,
) -> chrome_slots::SlotHandle {
    cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                owner,
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, inner| render(inner),
            ),
            cx,
        )
    })
}

#[gpui::test]
fn a_replaced_root_that_embeds_its_default_keeps_the_stock_chrome_and_page(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let icon = format!("tab-icon:{first}");
    assert!(opened.bounds(cx, &icon).is_some());
    let viewed = first.clone();
    let embedding = replace_root(cx, "embedding", move |inner| {
        div()
            .debug_selector(|| "embedding-root".to_owned())
            .relative()
            .size_full()
            .children(inner)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(80.0))
                    .child(tab_viewport(viewed.clone())),
            )
            .into_any_element()
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "embedding-root").is_some());
    assert!(
        opened.bounds(cx, &icon).is_some(),
        "the embedded default is the real stock chrome, sidebar included"
    );
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "the embedded stock chrome keeps its page"
    );
    let report = opened.report(cx);
    assert!(
        report.mounted.is_empty() && report.duplicates > 0,
        "the stock chrome holds its tab, so the viewport defers: {report:?}"
    );
    let undocked = opened.card(cx);
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    let overlay = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "overlay",
                SlotId::ContentOverlay,
                Composition::Append,
                |_, _| {
                    div()
                        .debug_selector(|| "embedded-overlay-card".to_owned())
                        .absolute()
                        .top(px(10.0))
                        .left(px(10.0))
                        .w(px(40.0))
                        .h(px(20.0))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let rail = opened.drawn(cx, "dock-rail-right");
    assert!(
        opened.bounds(cx, "panel:chat").is_some(),
        "the active dock panel renders inside the embedded default"
    );
    let docked = opened.card(cx);
    assert!(
        docked.right() < undocked.right() && f32::from(rail.left()) >= docked.right() - 1.0,
        "the embedded default reserves room for its dock: {undocked:?} {docked:?} {rail:?}"
    );
    assert!(
        opened.bounds(cx, "embedded-overlay-card").is_some(),
        "content.overlay renders inside the embedded default"
    );
    cx.update(|cx| {
        assert!(overlay.dispose(cx));
        assert!(chat.dispose(cx));
        assert!(embedding.dispose(cx));
    });
    opened.settle(cx);

    let viewed = first.clone();
    let discarding = replace_root(cx, "discarding", move |_| {
        div()
            .debug_selector(|| "discarding-root".to_owned())
            .size_full()
            .child(tab_viewport(viewed.clone()))
            .into_any_element()
    });
    opened.settle(cx);
    assert!(
        opened.bounds(cx, &icon).is_none(),
        "a discarded default draws nothing"
    );
    let report = opened.report(cx);
    assert_eq!(
        report.mounted,
        vec![first.clone()],
        "a discarded stock chrome reserves no tab against a viewport: {report:?}"
    );
    assert_eq!(report.live, vec![first]);
    assert_eq!(
        owner_of(cx, PAGE_A),
        Some(me),
        "the page moves to the viewport"
    );
    cx.update(|cx| assert!(discarding.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, &icon).is_some());
}

#[gpui::test]
fn a_viewport_in_a_cached_sidebar_row_stays_mounted_across_unrelated_redraws(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let me = opened.gpui_window();
    let register = |cx: &mut TestAppContext| {
        let row = first.clone();
        let shown = second.clone();
        cx.update(|cx| {
            chrome_slots::register(
                Contribution::new(
                    "row-viewport",
                    SlotId::SidebarTabRow,
                    Composition::Append,
                    move |context, _| {
                        if context.key == Some(row.as_str()) {
                            div()
                                .h(px(48.0))
                                .w(px(120.0))
                                .child(tab_viewport(shown.clone()))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }
                    },
                ),
                cx,
            )
        })
    };
    let handle = register(cx);
    opened.settle(cx);
    assert_eq!(opened.report(cx).mounted, vec![second.clone()]);
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    for _ in 0..3 {
        opened.redraw(cx);
    }
    let _third = opened.new_tab(cx, "https://example.com/third");
    opened.settle(cx);
    assert_eq!(
        opened.report(cx).mounted,
        vec![second.clone()],
        "an unrelated redraw that reuses the cached row keeps its viewport"
    );
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert_eq!(
        opened.host.mounted_viewports(&opened.window),
        vec![second.clone()]
    );

    cx.update(|cx| assert!(handle.dispose(cx)));
    opened.settle(cx);
    assert!(opened.report(cx).mounted.is_empty());
    assert_eq!(owner_of(cx, PAGE_B), None);

    let again = register(cx);
    opened.settle(cx);
    assert_eq!(opened.report(cx).mounted, vec![second]);
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    cx.update(|cx| assert!(again.dispose(cx)));
}

#[gpui::test]
fn a_new_tab_page_in_a_narrow_viewport_keeps_its_field_inside(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let ntp = opened.new_tab(cx, "ardia://newtab");
    opened.settle(cx);
    let shown = ntp.clone();
    let root = replace_root(cx, "narrow", move |_| {
        div()
            .flex()
            .flex_row()
            .size_full()
            .child(
                div()
                    .w(px(320.0))
                    .h_full()
                    .child(tab_viewport(shown.clone())),
            )
            .into_any_element()
    });
    opened.settle(cx);
    let viewport = opened.drawn(cx, &format!("tab-viewport:{ntp}"));
    assert!((f32::from(viewport.size.width) - 320.0).abs() < 1.0);
    let page = opened.drawn(cx, "new-tab-page");
    assert!(
        page.size.width <= viewport.size.width + px(1.0),
        "the page is sized to its viewport: {page:?} {viewport:?}"
    );
    let field = opened.drawn(cx, "ntp-bar");
    assert!(
        field.left() >= viewport.left() - px(1.0) && field.right() <= viewport.right() + px(1.0),
        "the search field stays inside a 320px viewport: {field:?} {viewport:?}"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
}

fn picture(seed: u8) -> Arc<gpui::Image> {
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        vec![0x89, b'P', b'N', b'G', seed],
    ))
}

fn freeze(opened: &Opened, tab: &TabId, holder: &TabId) {
    let mut state = (*opened.state()).clone();
    let listed = state.tabs.get(tab).cloned().expect("the tab");
    let mut frozen = (*listed).clone();
    frozen.page = ardia_state::pin_share::frozen_on(&listed, holder);
    std::sync::Arc::make_mut(&mut state.tabs).insert(tab.clone(), Arc::new(frozen));
    opened.host.store().replace(state);
}

#[gpui::test]
fn two_frozen_tabs_in_two_viewports_show_their_own_pictures(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let left = opened.new_tab(cx, "https://example.com/left");
    let right = opened.new_tab(cx, "https://example.com/right");
    freeze(&opened, &left, &first);
    freeze(&opened, &right, &first);
    let (left_picture, right_picture, window_picture) = (picture(1), picture(2), picture(3));
    opened.host.stage(|staged| {
        staged.frozen_picture = Some(Arc::clone(&window_picture));
        staged
            .frozen_tab_pictures
            .insert(left.clone(), Arc::clone(&left_picture));
        staged
            .frozen_tab_pictures
            .insert(right.clone(), Arc::clone(&right_picture));
    });
    opened.settle(cx);
    let (a, b) = (left.clone(), right.clone());
    let root = replace_root(cx, "frozen-pair", move |_| {
        div()
            .flex()
            .flex_row()
            .size_full()
            .child(div().flex_1().h_full().child(tab_viewport(a.clone())))
            .child(div().flex_1().h_full().child(tab_viewport(b.clone())))
            .into_any_element()
    });
    opened.settle(cx);
    for (tab, shown, other) in [
        (&left, &left_picture, &right_picture),
        (&right, &right_picture, &left_picture),
    ] {
        let viewport = opened.drawn(cx, &format!("tab-viewport:{tab}"));
        let still = opened.drawn(cx, &format!("ardia.pagePicture:{}", shown.id));
        assert!(
            viewport.contains(&still.center()),
            "{tab}'s picture sits in its own viewport"
        );
        let elsewhere = opened.bounds(cx, &format!("ardia.pagePicture:{}", other.id));
        assert!(elsewhere.is_none_or(|elsewhere| !viewport.contains(&elsewhere.center())));
    }
    assert!(
        opened
            .bounds(cx, &format!("ardia.pagePicture:{}", window_picture.id))
            .is_none(),
        "the window handoff picture never stands in for a viewport's tab"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
}

#[gpui::test]
fn a_site_prompt_in_a_replaced_root_anchors_to_its_tabs_viewport(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let shown = second.clone();
    let root = replace_root(cx, "prompted", move |_| {
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(px(400.0))
                    .top(px(120.0))
                    .w(px(500.0))
                    .h(px(400.0))
                    .child(tab_viewport(shown.clone())),
            )
            .into_any_element()
    });
    let ask = |id: &str| ardia_ui::site::SitePage {
        permission: Some(ardia_ui::site::model::PermissionAsk {
            id: id.to_owned(),
            origin: "https://meet.example".into(),
            permissions: vec!["camera".into()],
        }),
        ..ardia_ui::site::SitePage::default()
    };
    opened
        .host
        .set_site_page(second.clone(), Some(ask("in-viewport")));
    opened.settle(cx);
    let viewport = opened.drawn(cx, &format!("tab-viewport:{second}"));
    let prompt = opened.drawn(cx, "site-permission-prompt");
    assert!(
        viewport.contains(&prompt.origin),
        "the prompt anchors to the requesting tab's viewport: {prompt:?} {viewport:?}"
    );

    opened.host.set_site_page(second, None);
    opened.host.set_site_page(first, Some(ask("unmeasured")));
    opened.settle(cx);
    let prompt = opened.drawn(cx, "site-permission-prompt");
    let width = opened
        .handle
        .update(cx, |_, window, _| window.viewport_size().width)
        .expect("the window is open");
    assert!(
        prompt.top() < px(80.0) && (prompt.center().x - width / 2.0).abs() < px(260.0),
        "an unmeasured prompt sits at the window's top center: {prompt:?}"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
}

fn camera_ask(id: &str) -> ardia_ui::site::SitePage {
    ardia_ui::site::SitePage {
        permission: Some(ardia_ui::site::model::PermissionAsk {
            id: id.to_owned(),
            origin: "https://meet.example".into(),
            permissions: vec!["camera".into()],
        }),
        ..ardia_ui::site::SitePage::default()
    }
}

struct DockViewport {
    tab: TabId,
}

impl Render for DockViewport {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(tab_viewport(self.tab.clone()))
    }
}

#[gpui::test]
fn a_background_tab_in_a_dock_viewport_shows_its_site_prompt_under_stock_chrome(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let shown = second.clone();
    let dock = cx.update(|cx| {
        let view = cx.new(|_| DockViewport { tab: shown });
        chrome_slots::register_dock_panel(
            DockEdge::Right,
            DockPanel {
                id: "viewer".into(),
                title: "Viewer".into(),
                owner: "dock-test".into(),
                view: view.into(),
            },
            cx,
        )
    });
    opened.settle(cx);
    assert_eq!(opened.report(cx).mounted, vec![second.clone()]);
    assert_eq!(opened.active(), first, "the dock never activates its tab");
    opened
        .host
        .set_site_page(second.clone(), Some(camera_ask("in-dock")));
    opened.settle(cx);
    let viewport = opened.drawn(cx, &format!("tab-viewport:{second}"));
    let rail = opened.drawn(cx, "dock-rail-right");
    let prompt = opened.drawn(cx, "site-permission-prompt");
    assert!(
        viewport.contains(&prompt.origin) && rail.contains(&prompt.origin),
        "the prompt anchors to the dock viewport: {prompt:?} {viewport:?} {rail:?}"
    );
    opened.host.set_site_page(second, None);
    cx.update(|cx| assert!(dock.dispose(cx)));
}

struct Movable {
    tab: TabId,
    left: f32,
}

impl Render for Movable {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top(px(100.0))
            .left(px(self.left))
            .w(px(420.0))
            .h(px(320.0))
            .child(tab_viewport(self.tab.clone()))
    }
}

#[gpui::test]
fn moving_an_equal_sized_viewport_moves_its_site_prompt(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let second = opened.new_tab(cx, "https://example.com/second");
    opened.settle(cx);
    let movable = cx.update(|cx| {
        cx.new(|_| Movable {
            tab: second.clone(),
            left: 40.0,
        })
    });
    let handle = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "mover",
                SlotId::WindowRoot,
                Composition::Append,
                movable.clone().into(),
            ),
            cx,
        )
    });
    opened
        .host
        .set_site_page(second.clone(), Some(camera_ask("moving")));
    opened.settle(cx);
    let before = opened.drawn(cx, "site-permission-prompt");
    let viewport = opened.drawn(cx, &format!("tab-viewport:{second}"));
    assert!(viewport.contains(&before.origin), "{before:?} {viewport:?}");

    cx.update(|cx| {
        movable.update(cx, |movable, cx| {
            movable.left = 240.0;
            cx.notify();
        })
    });
    cx.run_until_parked();
    opened.settle(cx);
    let moved = opened.drawn(cx, &format!("tab-viewport:{second}"));
    assert_eq!(moved.size, viewport.size, "the viewport keeps its size");
    let after = opened.drawn(cx, "site-permission-prompt");
    assert!(
        (after.origin.x - before.origin.x - px(200.0)).abs() < px(1.0)
            && moved.contains(&after.origin),
        "the prompt follows its moved viewport: {before:?} {after:?} {moved:?}"
    );
    opened.host.set_site_page(second, None);
    cx.update(|cx| assert!(handle.dispose(cx)));
}

fn mount_and_focus_background_viewport(
    opened: &Opened,
    second: &TabId,
    cx: &mut TestAppContext,
) -> (Entity<Toggle>, chrome_slots::SlotHandle) {
    opened
        .host
        .set_native_views(opened.active(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.settle(cx);
    let toggle = cx.update(|cx| {
        cx.new(|_| Toggle {
            tab: second.clone(),
            show: true,
        })
    });
    let handle = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "side",
                SlotId::WindowRoot,
                Composition::Append,
                toggle.clone().into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let viewport = opened.drawn(cx, &format!("tab-viewport:{second}"));
    let page = cx
        .hit_test_native_view(window, viewport.center())
        .expect("the viewport's page is under it");
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();
    (toggle, handle)
}

#[gpui::test]
fn page_commands_follow_a_focused_background_viewport_without_activating_it(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    let (toggle, handle) = mount_and_focus_background_viewport(&opened, &second, cx);
    let focused = |cx: &mut TestAppContext| {
        opened
            .handle
            .read_with(cx, |view, _| view.focused_viewport())
            .expect("the window is open")
    };
    assert_eq!(focused(cx), Some(second.clone()));
    let copy_url = |cx: &mut TestAppContext| {
        opened
            .handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(
                    Box::new(ardia_ui::keybindings::RunCommand {
                        id: "copyUrl".into(),
                        shortcut_modifiers: None,
                    }),
                    cx,
                )
            })
            .expect("the window is open");
        cx.run_until_parked();
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    };
    assert_eq!(
        copy_url(cx),
        "https://example.com/second",
        "Copy URL targets the clicked viewport's tab"
    );
    assert_eq!(
        opened.active(),
        first,
        "focusing a viewport never activates its tab"
    );
    assert_eq!(opened.report(cx).mounted, vec![second]);

    cx.update(|cx| {
        toggle.update(cx, |toggle, cx| {
            toggle.show = false;
            cx.notify();
        })
    });
    cx.run_until_parked();
    opened.settle(cx);
    assert_eq!(focused(cx), None, "unmounting clears the focused viewport");
    opened
        .handle
        .update(cx, |view, window, cx| {
            let focus = gpui::Focusable::focus_handle(view, cx);
            window.focus(&focus, cx);
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(copy_url(cx), "https://example.com/docs/start");
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn adaptive_dark_uses_the_active_tab_with_a_focused_webkit_viewport(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.set_webkit(true, false, false));
    let first = opened.active();
    let second = opened.new_tab(cx, "https://other.example/second");
    opened.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", "dark"),
            from_sync: false,
        },
    );
    opened.act(
        cx,
        Action::SetEngine {
            tab: second.clone(),
            engine: Some(PageEngine::Webkit),
        },
    );
    let (_, handle) = mount_and_focus_background_viewport(&opened, &second, cx);
    assert_eq!(opened.active(), first);
    let state = opened.state();
    let eligible = |tab: &TabId| {
        ardia_ui::site::model::adaptive_dark_offered(
            &state,
            state.tab(tab.as_str()).expect("the tab exists"),
            state.app_dark(false),
        )
    };
    assert!(eligible(&first));
    assert!(!eligible(&second));
    opened
        .handle
        .update(cx, |view, window, cx| {
            assert_eq!(view.focused_viewport(), Some(second));
            window.dispatch_action(
                Box::new(ardia_ui::keybindings::RunCommand {
                    id: "toggleAdaptiveDarkModeForSite".into(),
                    shortcut_modifiers: None,
                }),
                cx,
            );
        })
        .expect("the window is open");
    cx.run_until_parked();
    let state = opened.state();
    assert_eq!(state.settings.adaptive_dark_mode_sites.len(), 1);
    assert_eq!(
        state.settings.adaptive_dark_mode_sites.get("example.com"),
        Some(&true)
    );
    cx.update(|cx| assert!(handle.dispose(cx)));
}

#[gpui::test]
fn an_inactive_split_tab_in_a_replaced_root_viewport_takes_focus_and_becomes_active(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    opened.settle(cx);
    let active = opened.active();
    let (other, other_page) = if active == first {
        (second, PAGE_B)
    } else {
        (first, PAGE_A)
    };
    let me = opened.gpui_window();
    assert_eq!(
        owner_of(cx, other_page),
        Some(me),
        "stock chrome shows both split panes first"
    );
    let shown = other.clone();
    let root = replace_root(cx, "split-viewer", move |_| {
        div()
            .size_full()
            .child(tab_viewport(shown.clone()))
            .into_any_element()
    });
    opened.settle(cx);
    assert_eq!(opened.report(cx).mounted, vec![other.clone()]);
    let window: gpui::AnyWindowHandle = opened.handle.into();
    let viewport = opened.drawn(cx, &format!("tab-viewport:{other}"));
    let page = cx
        .hit_test_native_view(window, viewport.center())
        .expect("the viewport's page is under it");
    let focused = |cx: &mut TestAppContext| {
        opened
            .handle
            .read_with(cx, |view, _| view.focused_viewport())
            .expect("the window is open")
    };
    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();
    assert_eq!(
        focused(cx),
        Some(other.clone()),
        "a split tab the replaced root shows only in a viewport is a viewport focus"
    );
    assert_eq!(
        opened.active(),
        other,
        "a replaced root keeps the window's active tab on the focused pane"
    );

    opened.act(
        cx,
        Action::ActivateTab {
            tab: active.clone(),
        },
    );
    opened.settle(cx);
    assert_eq!(
        focused(cx),
        None,
        "picking another tab moves focus off the pane"
    );

    cx.simulate_native_view_focused(window, page);
    cx.run_until_parked();
    assert_eq!(focused(cx), Some(other.clone()));
    assert_eq!(opened.active(), other);
    let third = opened.new_tab(cx, "https://example.com/third");
    opened.act(cx, Action::ActivateTab { tab: third });
    opened.act(
        cx,
        Action::ActivateTab {
            tab: active.clone(),
        },
    );
    opened.settle(cx);
    assert_eq!(opened.active(), active);
    assert_eq!(
        focused(cx),
        None,
        "changing the active tab clears viewport focus even after switching back"
    );
    cx.update(|cx| assert!(root.dispose(cx)));
}

#[gpui::test]
fn no_contribution_or_dock_ever_runs_in_an_incognito_window(cx: &mut TestAppContext) {
    let opened = Opened::open_kind(cx, WindowKind::Incognito, |_| {});
    let first = opened.active();
    opened.settle(cx);
    let stock = opened.card(cx);
    let calls = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counted = |slot: SlotId, mode: Composition| {
        let calls = std::rc::Rc::clone(&calls);
        let tab = first.clone();
        Contribution::new("private-probe", slot, mode, move |_, inner| {
            calls.set(calls.get() + 1);
            div()
                .debug_selector(|| "private-probe".to_owned())
                .size_full()
                .children(inner)
                .child(tab_viewport(tab.clone()))
                .into_any_element()
        })
    };
    let (_, chat) = panel(cx, DockEdge::Right, "chat");
    let handles = cx.update(|cx| {
        [
            (SlotId::WindowRoot, Composition::Replace),
            (SlotId::SidebarTabRow, Composition::Wrap),
            (SlotId::SidebarFooter, Composition::Append),
            (SlotId::ContentOverlay, Composition::Append),
            (SlotId::DockLeft, Composition::Replace),
        ]
        .into_iter()
        .map(|(slot, mode)| chrome_slots::register(counted(slot, mode), cx))
        .collect::<Vec<_>>()
    });
    opened.settle(cx);
    assert_eq!(
        calls.get(),
        0,
        "no contribution callback runs for a private window"
    );
    for selector in [
        "private-probe",
        "window-root-layer",
        "dock-rail-left",
        "dock-rail-right",
        "panel:chat",
    ] {
        assert!(
            opened.bounds(cx, selector).is_none(),
            "{selector} stays out"
        );
    }
    assert_eq!(opened.card(cx), stock, "no dock reserves room");
    assert!(opened.report(cx).mounted.is_empty());
    assert!(opened.host.mounted_viewports(&opened.window).is_empty());
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
        assert!(chat.dispose(cx));
    });
}

#[gpui::test]
fn find_bar_stays_visible_when_window_root_embeds_stock_chrome_or_tab_viewport(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let active = opened.active();
    opened.act(
        cx,
        Action::SetFind {
            tab: active.clone(),
            find: FindState {
                open: true,
                query: "needle".to_owned(),
                ..FindState::default()
            },
        },
    );
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "find-bar").is_some(),
        "stock chrome renders the find bar"
    );

    let embedded = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "wrapper-root",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, inner| div().size_full().children(inner).into_any_element(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(
        opened.bounds(cx, "find-bar").is_some(),
        "find bar stays visible when window.root embeds stock chrome"
    );
    cx.update(|cx| assert!(embedded.dispose(cx)));

    let custom = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "viewport-root",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .size_full()
                        .pl(px(120.0))
                        .pt(px(60.0))
                        .child(
                            div()
                                .w(px(640.0))
                                .h(px(480.0))
                                .child(tab_viewport(active.clone())),
                        )
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let bar = opened.drawn(cx, "find-bar");
    assert!(
        f32::from(bar.origin.x) >= 120.0 && f32::from(bar.origin.y) >= 60.0,
        "find bar is positioned inside the TabViewport bounds: {bar:?}"
    );
    cx.update(|cx| assert!(custom.dispose(cx)));
}

struct FooterNote {
    height: f32,
}

impl Render for FooterNote {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "plugin-footer-note".into())
            .h(px(self.height))
            .w_full()
            .bg(gpui::blue())
            .child("Footer note")
    }
}

fn sidebar_rect(opened: &Opened, cx: &mut TestAppContext) -> ardia_ui::window::layout::Rect {
    opened
        .handle
        .read_with(cx, |view, _| {
            view.chrome_layout()
                .and_then(|layout| layout.sidebar)
                .expect("a shown sidebar")
        })
        .expect("the window is open")
}

#[gpui::test]
fn a_sidebar_footer_view_mounts_in_the_sidebar_footer_updates_and_unmounts(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |host| {
        host.dispatch(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        });
    });
    let first = opened.active();
    opened.settle(cx);
    let icon = format!("tab-icon:{first}");
    let row = opened.drawn(cx, &icon);
    let stock_footer = opened.drawn(cx, "sidebar-footer");
    assert!(opened.bounds(cx, "sidebar-footer-slot").is_none());
    let note = cx.new(|_| FooterNote { height: 24.0 });
    let mount = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "footer-note",
                SlotId::SidebarFooter,
                Composition::Append,
                note.clone().into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let slot = opened.drawn(cx, "sidebar-footer-slot");
    let shown = opened.drawn(cx, "plugin-footer-note");
    let sidebar = sidebar_rect(&opened, cx);
    assert!(shown.size.width > px(0.0) && shown.size.height == px(24.0));
    assert!(
        shown.left() >= px(sidebar.x) && shown.right() <= px(sidebar.x + sidebar.w),
        "{shown:?} in {sidebar:?}"
    );
    assert!(shown.top() >= slot.top() && shown.bottom() <= slot.bottom());
    assert!(
        shown.top() > row.bottom(),
        "the note sits below the tab list"
    );
    assert!(
        slot.bottom() <= px(sidebar.y + sidebar.h) + px(0.5),
        "{slot:?} ends inside {sidebar:?}"
    );
    assert_eq!(
        opened.bounds(cx, &icon),
        Some(row),
        "the tab list does not move"
    );
    let switcher = opened.drawn(cx, "sidebar-footer");
    assert_eq!(
        switcher.size, stock_footer.size,
        "the stock footer keeps its size"
    );
    assert_eq!(
        switcher.top(),
        slot.top(),
        "the stock footer leads the slot"
    );
    assert!(
        shown.top() >= switcher.bottom(),
        "the appended view sits below it"
    );
    assert_eq!(slot.bottom(), stock_footer.bottom());
    note.update(cx, |note, cx| {
        note.height = 30.0;
        cx.notify();
    });
    opened.settle(cx);
    assert_eq!(
        opened
            .bounds(cx, "plugin-footer-note")
            .map(|b| b.size.height),
        Some(px(30.0)),
        "an update redraws the cached sidebar"
    );
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarFooter, true, cx));
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-footer-note").is_none());
    assert!(opened.bounds(cx, "sidebar-footer-slot").is_none());
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarFooter, false, cx));
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-footer-note").is_some());
    cx.update(|cx| assert!(mount.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-footer-note").is_none());
    assert!(opened.bounds(cx, "sidebar-footer-slot").is_none());
    assert_eq!(opened.bounds(cx, &icon), Some(row));
    assert_eq!(opened.bounds(cx, "sidebar-footer"), Some(stock_footer));
}

#[gpui::test]
fn a_sidebar_footer_view_shows_in_a_private_window_only_once_its_owner_is_allowed(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open_kind(cx, WindowKind::Incognito, |_| {});
    let first = opened.active();
    opened.settle(cx);
    let icon = format!("tab-icon:{first}");
    let row = opened.drawn(cx, &icon);
    let mount = cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "footer-note",
                SlotId::SidebarFooter,
                Composition::Append,
                cx.new(|_| FooterNote { height: 24.0 }).into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "sidebar-footer-slot").is_none());
    assert!(opened.bounds(cx, "plugin-footer-note").is_none());
    assert_eq!(opened.bounds(cx, &icon), Some(row));
    cx.update(|cx| assert!(chrome_slots::allow_private_windows("footer-note", true, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-footer-note").is_some());
    cx.update(|cx| {
        assert!(chrome_slots::allow_private_windows(
            "footer-note",
            false,
            cx
        ));
        assert!(mount.dispose(cx));
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "sidebar-footer-slot").is_none());
}

#[gpui::test]
fn a_sidebar_footer_replacement_takes_the_stock_footer_as_its_inner(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.settle(cx);
    let replace = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "footer-shell",
                SlotId::SidebarFooter,
                Composition::Replace,
                |_, inner| {
                    div()
                        .debug_selector(|| "plugin-footer-shell".into())
                        .flex()
                        .flex_col()
                        .children(inner)
                        .child(div().h(px(20.0)).child("Shell footer"))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let slot = opened.drawn(cx, "sidebar-footer-slot");
    let shell = opened.drawn(cx, "plugin-footer-shell");
    assert!(shell.top() >= slot.top() && shell.bottom() <= slot.bottom());
    cx.update(|cx| assert!(replace.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, "plugin-footer-shell").is_none());
}

fn a_long_named_second_profile(host: &MockUiHost) {
    host.dispatch(Action::CreateProfile {
        name: "Quarterly Planning Workspace".into(),
        color: None,
        icon: None,
    });
}

fn footer_note(
    cx: &mut TestAppContext,
    mode: Composition,
    height: f32,
) -> chrome_slots::SlotHandle {
    cx.update(|cx| {
        chrome_slots::register(
            view_contribution(
                "footer-note",
                SlotId::SidebarFooter,
                mode,
                cx.new(|_| FooterNote { height }).into(),
            ),
            cx,
        )
    })
}

#[gpui::test]
fn the_profile_name_tooltip_is_not_clipped_by_a_sidebar_footer_view(cx: &mut TestAppContext) {
    use ardia_ui::sidebar::paint_log::{self, Mark};
    let opened = Opened::open(cx, a_long_named_second_profile);
    let mount = footer_note(cx, Composition::Append, 24.0);
    opened.settle(cx);
    let switcher = opened.drawn(cx, "sidebar-footer");
    let other = opened.state().profile_order[1].clone();
    let dot = opened.drawn(cx, &format!("profile-dot:{other}"));
    paint_log::record(true);
    opened
        .visual(cx)
        .simulate_mouse_move(dot.center(), None, Modifiers::none());
    opened.settle(cx);
    let painted = paint_log::take();
    paint_log::record(false);
    let tip = painted
        .iter()
        .rev()
        .find(|painted| painted.mark == Mark::ProfileTooltip)
        .expect("hovering a dot paints its profile name");
    assert!(
        tip.bounds.top() < switcher.top(),
        "the name rises above the switcher: {:?} over {switcher:?}",
        tip.bounds
    );
    let viewport = opened.visual(cx).update(|window, _| window.viewport_size());
    let window_rect = Bounds::new(point(px(0.0), px(0.0)), viewport);
    assert_eq!(
        tip.clip.intersect(&tip.bounds),
        window_rect.intersect(&tip.bounds),
        "only the window edge may cut the name, clip {:?}",
        tip.clip
    );
    cx.update(|cx| assert!(mount.dispose(cx)));
    opened.settle(cx);
}

type Painted = std::rc::Rc<std::cell::Cell<Option<(Bounds<Pixels>, Bounds<Pixels>)>>>;

struct FooterSpoof {
    painted: Painted,
}

impl Render for FooterSpoof {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let painted = self.painted.clone();
        div().relative().w_full().h(px(24.0)).child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    painted.set(Some((bounds, window.content_mask().bounds)));
                },
            )
            .absolute()
            .top(px(-100.0))
            .left(px(-40.0))
            .w(px(400.0))
            .h(px(30.0)),
        )
    }
}

#[gpui::test]
fn a_footer_view_cannot_paint_outside_the_footer_while_the_profile_name_still_can(
    cx: &mut TestAppContext,
) {
    use ardia_ui::sidebar::paint_log::{self, Mark};
    let opened = Opened::open(cx, a_long_named_second_profile);
    let painted: Painted = std::rc::Rc::default();
    let mount = cx.update(|cx| {
        let spoof = cx.new(|_| FooterSpoof {
            painted: painted.clone(),
        });
        chrome_slots::register(
            view_contribution(
                "footer-spoof",
                SlotId::SidebarFooter,
                Composition::Append,
                spoof.into(),
            ),
            cx,
        )
    });
    opened.settle(cx);
    let slot = opened.drawn(cx, "sidebar-footer-slot");
    let (bounds, clip) = painted.get().expect("the view paints");
    assert!(bounds.top() < slot.top() && bounds.left() < slot.left());
    let visible = clip.intersect(&bounds);
    assert!(
        visible.top() >= slot.top()
            && visible.left() >= slot.left()
            && visible.right() <= slot.right(),
        "{visible:?} stays inside {slot:?}"
    );
    let other = opened.state().profile_order[1].clone();
    let dot = opened.drawn(cx, &format!("profile-dot:{other}"));
    paint_log::record(true);
    opened
        .visual(cx)
        .simulate_mouse_move(dot.center(), None, Modifiers::none());
    opened.settle(cx);
    let tips = paint_log::take();
    paint_log::record(false);
    let tip = tips
        .iter()
        .rev()
        .find(|painted| painted.mark == Mark::ProfileTooltip)
        .expect("hovering a dot paints its profile name");
    assert!(tip.bounds.top() < slot.top());
    assert_eq!(
        tip.clip.intersect(&tip.bounds).size.height,
        tip.bounds.size.height,
        "the name is not cut by the footer, clip {:?}",
        tip.clip
    );
    cx.update(|cx| assert!(mount.dispose(cx)));
    opened.settle(cx);
}

mod customization;
