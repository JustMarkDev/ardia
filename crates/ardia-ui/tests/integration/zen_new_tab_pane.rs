use ardia_state::windows::WindowKind;
use ardia_ui::chrome_slots::{self, Composition, Contribution, SlotId};
use ardia_ui::window::viewports::tab_viewport;
use gpui::IntoElement;
use gpui::ParentElement;
use gpui::Styled;
use gpui::{Modifiers, TestAppContext, VisualTestContext, div};

use crate::common::Opened;

fn open(cx: &mut TestAppContext) -> Opened {
    Opened::launch(cx, WindowKind::Main, "https://example.com/zen", |_| {})
}

#[gpui::test]
fn clicking_an_inactive_new_tab_pane_body_makes_it_the_active_tab(cx: &mut TestAppContext) {
    let opened = open(cx);
    let first = opened.active_tab().expect("an active tab");
    let ntp = opened.new_tab(cx, "ardia://newtab");
    opened.settle(cx);
    assert_eq!(opened.active_tab(), Some(first.clone()));
    let (left, right) = (first, ntp.clone());
    let root = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "zen",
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
    assert!(report.live.contains(&ntp), "{report:?}");

    let mut visual = VisualTestContext::from_window(opened.handle.into(), cx);
    let selector: &'static str = Box::leak(format!("tab-viewport:{ntp}").into_boxed_str());
    let pane = visual.debug_bounds(selector).expect("the new tab pane");
    visual.simulate_click(pane.center(), Modifiers::none());
    visual.run_until_parked();
    opened.settle(cx);
    assert_eq!(
        opened.active_tab(),
        Some(ntp),
        "a click on a drawn pane activates its tab like a native page's focus does"
    );

    cx.update(|cx| assert!(root.dispose(cx)));
}
