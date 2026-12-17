use ardia_state::{GroupId, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, InWindow, leak};

const LONG_TOP: &str = "Research reading list for the quarterly planning review";
const LONG_NESTED: &str = "Nested notes from every design critique this month";

fn group(browser: &Browser, cx: &mut TestAppContext, tabs: &[&TabId], name: &str) -> GroupId {
    browser.group_tabs(cx, tabs.iter().map(|t| (*t).clone()).collect(), name, false);
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn painted_labels(browser: &Browser, cx: &mut TestAppContext) -> Vec<Bounds<Pixels>> {
    let _ = crate::primitives::fade_label::take_painted_labels();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    crate::primitives::fade_label::take_painted_labels()
        .into_iter()
        .map(|(bounds, _)| bounds)
        .collect()
}

#[gpui::test]
fn a_long_group_title_fades_out_a_spacing_step_before_its_chevron(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.test/");
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    browser.settle_rows(cx);
    let top = group(&browser, cx, &[&a, &b, &c], LONG_TOP);
    let nested = group(&browser, cx, &[&b, &c], LONG_NESTED);
    assert_eq!(
        browser.state().groups[&nested].parent_id.as_ref(),
        Some(&top),
        "the second group nests in the first"
    );
    let labels = painted_labels(&browser, cx);
    for (name, id) in [("top-level", &top), ("nested", &nested)] {
        let chevron = browser.drawn(cx, leak(format!("group-chevron:{id}")));
        let row = chevron.center().y;
        let title = labels
            .iter()
            .filter(|label| label.top() <= row && label.bottom() >= row)
            .filter(|label| label.left() < chevron.left())
            .max_by(|x, y| f32::from(x.right()).total_cmp(&f32::from(y.right())))
            .unwrap_or_else(|| panic!("the {name} group paints its title beside the chevron"));
        let gap = f32::from(chevron.left() - title.right());
        assert!(
            gap + 0.01 >= ardia_theme::tokens::space::XS,
            "the {name} title's fade ends {gap:.1} pt before its chevron"
        );
    }
}
