use super::*;
use ardia_state::windows::{Popover, Toast, ToastKind};
use ardia_ui::shell_widgets::{WidgetPolicy, plugin_widgets};
use ardia_ui::sidebar::tab_switcher;

#[gpui::test]
fn transient_surfaces_follow_browser_visibility_and_find_uses_the_active_tab(
    cx: &mut TestAppContext,
) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let slots = [
        SlotId::BookmarksBar,
        SlotId::FindBar,
        SlotId::DownloadsPopover,
        SlotId::ToastRoot,
    ];
    let (seen, handles) = sidebar_slots::trace(cx, &slots);
    opened.settle(cx);
    assert!(seen.borrow().is_empty());
    opened.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("bookmarksBar", "always"),
            from_sync: false,
        },
    );
    opened.act(
        cx,
        Action::SetFind {
            tab: opened.active(),
            find: FindState {
                open: true,
                query: "plugins".into(),
                ..FindState::default()
            },
        },
    );
    opened.settle(cx);
    opened.act(
        cx,
        Action::SetPopover {
            window: opened.window.clone(),
            popover: Some(Popover::Downloads),
        },
    );
    opened.settle(cx);
    opened.act(
        cx,
        Action::PushToast {
            window: opened.window.clone(),
            toast: Toast {
                id: 67,
                kind: ToastKind::Info,
                message: "Test toast".into(),
                icon: None,
                action: None,
                created_at: ardia_state::store::now_ms(),
                expires_at: None,
            },
        },
    );
    opened.settle(cx);
    for slot in slots {
        let key = (slot == SlotId::FindBar).then(|| opened.active().to_string());
        assert!(seen.borrow().contains(&(slot, key)), "{slot:?}");
    }
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
}

#[gpui::test]
fn both_switcher_layouts_expose_the_same_slot(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    opened.new_tab(cx, "https://example.com/background");
    let (seen, handles) = sidebar_slots::trace(cx, &[SlotId::TabSwitcherRoot]);
    for layout in ["thumbnails", "compactList"] {
        opened.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("tabSwitcherView", layout)
                    .set("tabSwitcherOrder", "inOrder"),
                from_sync: false,
            },
        );
        seen.borrow_mut().clear();
        let window = opened.window.as_str();
        tab_switcher::step(
            &opened.state(),
            window,
            false,
            Instant::now() - Duration::from_secs(1),
        );
        opened.settle(cx);
        tab_switcher::cancel(window);
        assert!(
            seen.borrow().contains(&(SlotId::TabSwitcherRoot, None)),
            "{layout}"
        );
    }
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
}

fn check_thumbnail(cx: &mut TestAppContext, kind: WindowKind, allowed: bool, visible: bool) {
    let opened = Opened::open_kind(cx, kind, |_| {});
    let tab = opened.active();
    let other = opened
        .host
        .open_window(WindowKind::Main, Some("https://example.com/other"))
        .unwrap();
    let foreign = opened
        .state()
        .active_tab(other.as_str())
        .unwrap()
        .id
        .clone();
    let picture = Arc::new(gpui::RenderImage::new([image::Frame::new(
        image::RgbaImage::new(4, 3),
    )]));
    opened.host.set_tab_picture(&foreign, picture.clone());
    let source = MemorySource::new();
    source.insert(
        "preview.tsx",
        r#"
import { TabThumbnail } from "ardia/widgets";
export default function Preview(props: { local: string, foreign: string }) {
  return <div class="size-full">
    <TabThumbnail class="w-24 h-16" tabId={props.local} radius={8}/>
    <TabThumbnail class="w-24 h-16" tabId={props.foreign}/>
  </div>;
}
"#,
    );
    let widgets = plugin_widgets(&WidgetPolicy {
        tab_viewport: allowed,
        ..WidgetPolicy::default()
    });
    let runtime =
        ShellRuntime::spawn(RuntimeConfig::memory(source).widgets(Arc::new(widgets))).unwrap();
    let spec = MountSpec::new("preview.tsx")
        .props(json!({"local":tab.as_str(),"foreign":foreign.as_str()}));
    let shell = cx.update(|cx| cx.new(|cx| ShellView::manual(runtime.clone(), spec, cx)));
    let root = cx.update(|cx| {
        chrome_slots::allow_private_windows("preview", true, cx);
        chrome_slots::register(
            view_contribution(
                "preview",
                SlotId::WindowRoot,
                Composition::Replace,
                shell.clone().into(),
            ),
            cx,
        )
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        let ready = cx.update(|cx| {
            shell.update(cx, |view, cx| {
                view.flush(SHELL_TIMEOUT, cx);
                assert!(view.failure().is_none());
                view.snapshot().is_some()
            })
        });
        opened.settle(cx);
        if ready {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(opened.report(cx).live.is_empty());
    assert!(opened.bounds(cx, "tab-thumbnail").is_none());
    opened.host.set_tab_picture(&tab, picture);
    cx.run_until_parked();
    assert_eq!(opened.bounds(cx, "tab-thumbnail").is_some(), visible);
    let requested = opened.host.wanted_pictures();
    assert_eq!(requested.contains(&tab), visible);
    assert!(!requested.contains(&foreign));
    cx.update(|cx| assert!(root.dispose(cx)));
}

#[gpui::test]
fn thumbnail_reads_only_local_cached_pictures_without_mounting_a_viewport(cx: &mut TestAppContext) {
    check_thumbnail(cx, WindowKind::Main, true, true);
}

#[gpui::test]
fn thumbnail_requires_viewport_access(cx: &mut TestAppContext) {
    check_thumbnail(cx, WindowKind::Main, false, false);
}

#[gpui::test]
fn thumbnail_never_reads_private_pictures_even_with_private_chrome_access(cx: &mut TestAppContext) {
    check_thumbnail(cx, WindowKind::Incognito, true, false);
}

#[gpui::test]
fn peek_exposes_the_preview_tab_and_keeps_native_dismissal(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    let (seen, handles) = sidebar_slots::trace(cx, &[SlotId::PeekRoot]);
    let preview = opened
        .host
        .store()
        .dispatch(Action::OpenPeek {
            window: opened.window.clone(),
            url: "https://example.com/preview".into(),
            source: Some(opened.active()),
        })
        .expect("peek opens")
        .tab
        .expect("preview tab");
    opened.settle(cx);
    assert!(
        seen.borrow()
            .contains(&(SlotId::PeekRoot, Some(preview.to_string())))
    );
    assert!(opened.bounds(cx, "peek-scrim").is_some());
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
}
