use super::*;
use chrome_slots::inspection::{self, Inspection};

#[gpui::test]
fn picking_a_group_captures_its_key_without_collapsing_it(cx: &mut TestAppContext) {
    let _clock = crate::common::SteppedClock::start();
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/b");
    opened.act(
        cx,
        Action::CreateGroup {
            tabs: vec![first.clone(), second],
            name: "Reading".into(),
        },
    );
    opened.settle(cx);
    let group = opened.state().group_of(first.as_str()).unwrap().id.clone();
    cx.update(|cx| {
        inspection::change(
            Inspection {
                picking: true,
                ..Default::default()
            },
            cx,
        )
    });
    opened.settle(cx);
    click(&opened, cx, "group-header");
    let selection = inspection::state().selected.unwrap();
    assert_eq!(selection.slot, SlotId::SidebarGroupRow);
    assert_eq!(selection.key.as_deref(), Some(group.as_str()));
    assert!(!opened.state().groups[&group].collapsed);
    cx.update(inspection::reset);
    opened.settle(cx);
    click(&opened, cx, "group-header");
    assert!(opened.state().groups[&group].collapsed);
}

#[gpui::test]
fn wrapping_and_inspecting_the_sidebar_preserve_native_regions(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let regions = |cx: &mut TestAppContext| {
        opened.settle(cx);
        [
            "sidebar-header",
            "arc-address",
            "sidebar-pages",
            "sidebar-footer",
        ]
        .map(|name| opened.bounds(cx, name))
    };
    for address in ["toolbar", "sidebar"] {
        opened.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("addressBar", address),
                from_sync: false,
            },
        );
        let original = regions(cx);
        assert!(original[0].is_some());
        assert_eq!(original[1].is_some(), address == "sidebar");
        assert!(original[2].is_some());
        let layout = cx.update(|cx| {
            chrome_slots::register(
                Contribution::new(
                    "layout",
                    SlotId::SidebarLayout,
                    Composition::Wrap,
                    |_, stock| stock.unwrap(),
                ),
                cx,
            )
        });
        assert_eq!(regions(cx), original);
        cx.update(|cx| assert!(layout.dispose(cx)));
        cx.update(|cx| {
            inspection::change(
                Inspection {
                    picking: true,
                    ..Default::default()
                },
                cx,
            )
        });
        assert_eq!(regions(cx), original);
        click(&opened, cx, "sidebar-pages");
        assert_eq!(
            inspection::state().selected.unwrap().slot,
            SlotId::SidebarLayout
        );
        assert_eq!(regions(cx), original);
        cx.update(inspection::reset);
    }
}

#[gpui::test]
fn sidebar_layout_can_move_native_pages_and_expose_button_keys(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let tab = opened.active();
    let (seen, _handles) = sidebar_slots::trace(cx, &[SlotId::ComponentButton]);
    let _layout = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "layout",
                SlotId::SidebarLayout,
                Composition::Replace,
                |_, _| {
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .debug_selector(|| "reordered".into())
                        .child(native_slot(Some("sidebar.pages".into())))
                        .child(native_slot(Some("sidebar.header".into())))
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    assert!(opened.bounds(cx, "reordered").is_some());
    assert!(opened.bounds(cx, &format!("tab-icon:{tab}")).is_some());
    assert!(
        seen.borrow()
            .iter()
            .any(|(_, key)| key.as_deref().is_some_and(|key| key.starts_with("icon/")))
    );
}

fn pick(opened: &Opened, cx: &mut TestAppContext, selector: &str) -> inspection::Selection {
    cx.update(|cx| {
        inspection::change(
            Inspection {
                picking: true,
                ..Default::default()
            },
            cx,
        )
    });
    opened.settle(cx);
    click(opened, cx, selector);
    let selection = inspection::state().selected.unwrap();
    cx.update(inspection::reset);
    selection
}

#[gpui::test]
fn picking_stock_tab_and_split_divider_needs_no_plugin(cx: &mut TestAppContext) {
    let _clock = crate::common::SteppedClock::start();
    let opened = Opened::open(cx, |_| {});
    let tab = opened.active();
    opened.act(
        cx,
        Action::SetTabLayout {
            window: Some(opened.window.clone()),
            layout: ardia_state::model::TabLayout::Top,
        },
    );
    let chosen = pick(&opened, cx, &format!("strip-tab:{tab}"));
    assert_eq!(chosen.slot, SlotId::TabStripTab);
    assert_eq!(chosen.key.as_deref(), Some(tab.as_str()));
    let second = opened.new_tab(cx, "https://example.org/b");
    opened.act(
        cx,
        Action::SplitTabs {
            tabs: vec![tab.clone(), second],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    let split = opened.state().split_of(tab.as_str()).unwrap().id.clone();
    let chosen = pick(&opened, cx, "split-handle-0");
    assert_eq!(chosen.slot, SlotId::ContentSplitDivider);
    assert_eq!(chosen.key, Some(format!("{split}:0")));
}

#[gpui::test]
fn pick_frontmost_toast_over_content(cx: &mut TestAppContext) {
    use ardia_state::windows::{Toast, ToastKind};
    let opened = Opened::open(cx, |host| host.enable_page_slots());
    opened.act(
        cx,
        Action::PushToast {
            window: opened.window.clone(),
            toast: Toast {
                id: 67,
                kind: ToastKind::Info,
                message: "Reading list".into(),
                icon: None,
                action: None,
                created_at: ardia_state::store::now_ms(),
                expires_at: None,
            },
        },
    );
    opened.settle(cx);
    assert_eq!(pick(&opened, cx, "toast").slot, SlotId::ToastRoot);
}

#[gpui::test]
fn held_download_bypasses_plugin_views_until_resolved(cx: &mut TestAppContext) {
    use ardia_state::{
        DownloadId,
        downloads::{Download, DownloadState},
        windows::Popover,
    };
    let opened = Opened::launch(cx, WindowKind::Main, "ardia://downloads", |_| {});
    let slots = [SlotId::DownloadsRoot, SlotId::DownloadsPopover];
    let mut download = Download {
        id: DownloadId::new("held"),
        url: "https://example.org/report.pdf".into(),
        filename: "report.pdf".into(),
        path: "/tmp/held-test.pdf".into(),
        state: DownloadState::Downloading,
        failure_reason: None,
        paused: false,
        dangerous: Some(true),
        received: 25.,
        total: 25.,
        speed: 0.,
        mime_type: "application/pdf".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    };
    opened.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(download.clone()),
        },
    );
    opened.act(
        cx,
        Action::SetPopover {
            window: opened.window.clone(),
            popover: Some(Popover::Downloads),
        },
    );
    let (seen, _handles) = sidebar_slots::trace(cx, &slots);
    opened.settle(cx);
    assert!(seen.borrow().is_empty());
    download.dangerous = Some(false);
    opened.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(download),
        },
    );
    opened.settle(cx);
    for slot in slots {
        assert!(seen.borrow().iter().any(|(s, _)| *s == slot), "{slot:?}");
    }
}
