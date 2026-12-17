use crate::common::Opened;
use ardia_state::{Action, model::Orientation, windows::WindowKind};
use ardia_ui::chrome_slots::{self, Composition, Contribution, SlotHandle, SlotId};
use ardia_ui::window::page_overlays::PageOverlay;
use gpui::{TestAppContext, div, prelude::*, px};

fn install(cx: &mut TestAppContext, slot: SlotId, mode: Composition) -> SlotHandle {
    cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("panes", slot, mode, move |ctx, inner| {
                let label = format!("{}:{}", ctx.slot.as_str(), ctx.key.unwrap_or_default());
                div()
                    .debug_selector(move || label)
                    .w_full()
                    .when(slot.layered(), |d| d.h_full())
                    .when(!slot.layered(), |d| d.h(px(14.0)))
                    .when(mode == Composition::Wrap, |d| d.children(inner))
                    .into_any_element()
            }),
            cx,
        )
    })
}

#[gpui::test]
fn content_slots_keep_the_page_rect_and_receive_the_active_tab(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "https://example.org/", |_| {});
    let tab = opened.active();
    let before = opened.drawn(cx, "page");
    let slots = [
        SlotId::ContentRoot,
        SlotId::ContentTopBar,
        SlotId::ContentBottomBar,
        SlotId::ContentStatusBar,
    ];
    let handles = slots.map(|slot| install(cx, slot, Composition::Wrap));
    opened.host.set_page_overlay(
        tab.clone(),
        PageOverlay {
            status: Some("https://example.org/target".into()),
            ..Default::default()
        },
    );
    opened.settle(cx);
    assert_eq!(opened.bounds(cx, "page"), Some(before));
    for slot in slots {
        let name = format!("{}:{tab}", slot.as_str());
        let bounds = opened
            .bounds(cx, &name)
            .unwrap_or_else(|| panic!("missing slot {name}"));
        if slot == SlotId::ContentTopBar {
            assert_eq!(bounds.top(), before.top());
        }
        if slot == SlotId::ContentBottomBar {
            assert_eq!(bounds.bottom(), before.bottom());
        }
    }
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert_eq!(opened.bounds(cx, "page"), Some(before));
    for slot in slots {
        assert!(
            opened
                .bounds(cx, &format!("{}:{tab}", slot.as_str()))
                .is_none()
        );
    }
}

#[gpui::test]
fn new_tab_replacement_can_be_muted_to_restore_the_native_page(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "ardia://newtab", |_| {});
    let selector = format!("newTab.root:{}", opened.active());
    let handle = install(cx, SlotId::NewTabRoot, Composition::Replace);
    opened.settle(cx);
    assert!(opened.bounds(cx, &selector).is_some());
    assert!(opened.bounds(cx, "new-tab-page").is_none());
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::NewTabRoot, true, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, &selector).is_none());
    assert!(opened.bounds(cx, "new-tab-page").is_some());
    cx.update(|cx| {
        chrome_slots::set_muted(SlotId::NewTabRoot, false, cx);
        assert!(handle.dispose(cx));
    });
}

#[gpui::test]
fn split_slots_identify_each_pane_and_keep_the_resize_target(cx: &mut TestAppContext) {
    let _clock = crate::common::SteppedClock::start();
    let opened = Opened::launch(cx, WindowKind::Main, "https://example.org/", |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.org/second");
    opened.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation: Orientation::Horizontal,
        },
    );
    opened.settle(cx);
    let split = opened
        .state()
        .split_of(first.as_str())
        .expect("split")
        .id
        .clone();
    let before = opened.drawn(cx, "split-handle-0");
    let panes = install(cx, SlotId::ContentRoot, Composition::Wrap);
    let divider = install(cx, SlotId::ContentSplitDivider, Composition::Replace);
    let bar = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "single",
                SlotId::ContentTopBar,
                Composition::Replace,
                |ctx, _| {
                    let key = ctx.key.unwrap_or_default().to_owned();
                    div()
                        .debug_selector(move || format!("only:{key}"))
                        .h(px(16.))
                        .w_full()
                        .into_any_element()
                },
            )
            .for_key(first.as_str().to_owned()),
            cx,
        )
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, &format!("only:{first}")).is_some());
    assert!(opened.bounds(cx, &format!("only:{second}")).is_none());
    for tab in [first, second] {
        assert!(opened.bounds(cx, &format!("content.root:{tab}")).is_some());
    }
    assert_eq!(opened.bounds(cx, "split-handle-0"), Some(before));
    assert!(
        opened
            .bounds(cx, &format!("content.splitDivider:{split}:0"))
            .is_some()
    );
    cx.update(|cx| {
        assert!(bar.dispose(cx));
        assert!(panes.dispose(cx));
        assert!(divider.dispose(cx));
    });
}

#[gpui::test]
fn wrapping_content_keeps_a_single_native_surface_under_the_bar(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "https://example.org/", |host| {
        host.enable_page_slots()
    });
    let tab = opened.active();
    opened.settle(cx);
    let baseline = opened.host.measured_page_slots();
    assert_eq!(baseline.len(), 1);
    let root = install(cx, SlotId::ContentRoot, Composition::Wrap);
    let bar = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "strip",
                SlotId::ContentTopBar,
                Composition::Append,
                |_, _| {
                    div()
                        .w(px(100.))
                        .h(px(20.))
                        .bg(gpui::red())
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert_eq!(opened.host.measured_page_slots(), baseline);
    let holes = opened.host.measured_page_holes_for(&tab);
    assert!(!holes.is_empty());
    assert!(
        holes
            .iter()
            .all(|hole| hole.frame.height < baseline[0].1.height)
    );
    cx.update(|cx| {
        assert!(root.dispose(cx));
        assert!(bar.dispose(cx));
    });
    opened.settle(cx);
    assert!(opened.host.measured_page_holes_for(&tab).is_empty());
}

#[gpui::test]
fn plugin_page_actions_require_the_active_tab_and_a_live_contribution(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "https://example.org/", |_| {});
    let active = opened.active();
    let background = opened.new_tab(cx, "https://example.com/");
    opened.settle(cx);
    let handle = install(cx, SlotId::MenusPage, Composition::Replace);
    let show = |cx: &mut TestAppContext, tab: &ardia_state::TabId| {
        opened
            .handle
            .update(cx, |view, window, cx| {
                view.show_plugin_page_menu(tab.clone(), window, cx);
            })
            .unwrap();
        opened.settle(cx);
        opened.bounds(cx, &format!("menus.page:{tab}")).is_some()
    };
    assert!(!show(cx, &background));
    assert!(show(cx, &active));
    cx.update(|cx| handle.dispose(cx));
    assert!(!show(cx, &active));
}
