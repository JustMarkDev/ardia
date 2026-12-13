use super::*;
use ardia_state::model::{TabLayout, TabPin};
use std::{cell::RefCell, collections::HashSet, rc::Rc};

type Seen = Rc<RefCell<HashSet<(SlotId, Option<String>)>>>;

pub(super) fn trace(
    cx: &mut TestAppContext,
    slots: &[SlotId],
) -> (Seen, Vec<chrome_slots::SlotHandle>) {
    let seen = Seen::default();
    let handles = cx.update(|cx| {
        slots
            .iter()
            .map(|&slot| {
                let seen = seen.clone();
                chrome_slots::register(
                    Contribution::new("trace", slot, Composition::Wrap, move |context, inner| {
                        seen.borrow_mut()
                            .insert((context.slot, context.key.map(str::to_owned)));
                        inner.expect("a native element")
                    }),
                    cx,
                )
            })
            .collect()
    });
    (seen, handles)
}

#[gpui::test]
fn sidebar_slots_preserve_members_and_restore_group_header_after_muting(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/b");
    let tile = opened.new_tab(cx, "https://example.com/c");
    opened.act(
        cx,
        Action::SetPin {
            tab: tile,
            pin: Some(TabPin::TILE),
        },
    );
    opened.act(
        cx,
        Action::CreateGroup {
            tabs: vec![first.clone(), second],
            name: "Reading".into(),
        },
    );
    opened.settle(cx);
    let state = opened.state();
    let group = state.group_of(first.as_str()).expect("group").id.clone();
    let profile = state.windows[&opened.window].profile_id.to_string();
    let initial = opened.bounds(cx, "group-header").expect("stock header");
    let (seen, handles) = trace(
        cx,
        &[
            SlotId::SidebarRoot,
            SlotId::SidebarHeader,
            SlotId::SidebarPinned,
            SlotId::SidebarTabs,
        ],
    );
    let replacement = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "groups",
                SlotId::SidebarGroupRow,
                Composition::Replace,
                |context, _| {
                    let id = context.key.unwrap_or_default().to_owned();
                    div()
                        .w_full()
                        .h(px(32.))
                        .debug_selector(move || format!("custom-group:{id}"))
                        .into_any_element()
                },
            )
            .for_key(group.to_string()),
            cx,
        )
    });
    opened.settle(cx);
    for (slot, key) in [
        (SlotId::SidebarRoot, None),
        (SlotId::SidebarHeader, None),
        (SlotId::SidebarPinned, Some(profile.clone())),
        (SlotId::SidebarTabs, Some(profile)),
    ] {
        assert!(seen.borrow().contains(&(slot, key)), "{slot:?}");
    }
    let marker = format!("custom-group:{group}");
    assert!(opened.bounds(cx, &marker).is_some());
    assert!(opened.bounds(cx, "group-header").is_none());
    assert!(opened.bounds(cx, &format!("tab-icon:{first}")).is_some());
    cx.update(|cx| assert!(chrome_slots::set_muted(SlotId::SidebarGroupRow, true, cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, &marker).is_none());
    assert_eq!(opened.bounds(cx, "group-header"), Some(initial));
    cx.update(|cx| {
        assert!(chrome_slots::set_muted(SlotId::SidebarGroupRow, false, cx));
        assert!(replacement.dispose(cx));
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    click(&opened, cx, "group-header");
    assert!(opened.state().groups[&group].collapsed);
}

#[gpui::test]
fn horizontal_slots_reserve_accessory_room_and_restore_strip_geometry(cx: &mut TestAppContext) {
    let opened = Opened::open(cx, |_| {});
    let first = opened.active();
    opened.act(
        cx,
        Action::SetTabLayout {
            window: Some(opened.window.clone()),
            layout: TabLayout::Top,
        },
    );
    opened.settle(cx);
    let selector = format!("strip-tab:{first}");
    let initial = opened.bounds(cx, &selector).expect("stock strip tab");
    let (seen, handles) = trace(
        cx,
        &[
            SlotId::TabStripRoot,
            SlotId::TabStripLeading,
            SlotId::TabStripTrailing,
            SlotId::TabStripTab,
        ],
    );
    opened.settle(cx);
    for slot in [
        SlotId::TabStripRoot,
        SlotId::TabStripLeading,
        SlotId::TabStripTrailing,
    ] {
        assert!(seen.borrow().contains(&(slot, None)), "{slot:?}");
    }
    assert!(
        seen.borrow()
            .contains(&(SlotId::TabStripTab, Some(first.to_string())))
    );
    assert!(opened.bounds(cx, &selector).expect("wrapped tab").left() > initial.left());
    cx.update(|cx| {
        for handle in handles {
            assert!(handle.dispose(cx));
        }
    });
    opened.settle(cx);
    assert_eq!(opened.bounds(cx, &selector), Some(initial));
}
