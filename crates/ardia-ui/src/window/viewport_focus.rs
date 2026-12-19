#[cfg(kani)]
type TabId = u8;
#[cfg(not(kani))]
use ardia_state::TabId;
#[cfg(not(kani))]
use gpui::{App, InteractiveElement, MouseButton, MouseDownEvent, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewportFocus {
    pub focused: (TabId, Option<TabId>),
    pub activate: Option<TabId>,
}

pub fn clicked_viewport(tab: &TabId, active: Option<&TabId>, root_replaced: bool) -> ViewportFocus {
    if !root_replaced || active == Some(tab) {
        return ViewportFocus {
            focused: (tab.clone(), active.cloned()),
            activate: None,
        };
    }
    ViewportFocus {
        focused: (tab.clone(), Some(tab.clone())),
        activate: Some(tab.clone()),
    }
}

#[cfg(any(kani, test))]
fn check_focus(tab: TabId, active: Option<TabId>, replaced: bool) {
    let click = clicked_viewport(&tab, active.as_ref(), replaced);
    let expected = if replaced {
        Some(&tab)
    } else {
        active.as_ref()
    };
    assert_eq!(click.focused.0, tab);
    assert_eq!(click.focused.1.as_ref(), expected);
    assert_eq!(click.activate.is_some(), expected != active.as_ref());
    assert_eq!(click.activate.as_ref().or(active.as_ref()), expected);
}

#[cfg(kani)]
#[kani::proof]
fn pane_focus() {
    check_focus(kani::any(), kani::any(), kani::any());
}

#[test]
fn focus_survives_exactly_the_activation_it_requests() {
    let tab = TabId::from("pane");
    for active in [None, Some(tab.clone()), Some(TabId::from("other"))] {
        for replaced in [false, true] {
            check_focus(tab.clone(), active.clone(), replaced);
        }
    }
}

#[cfg(not(kani))]
pub fn activates_on_press<E: InteractiveElement>(shell: E, tab: &TabId) -> E {
    let tab = tab.clone();
    shell.capture_any_mouse_down(
        move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            if event.button != MouseButton::Left {
                return;
            }
            if let Some(Some(root)) =
                window.root::<crate::window::browser_window::BrowserWindowView>()
            {
                root.update(cx, |view, cx| view.pane_focused(tab.clone(), window, cx));
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_a_pane_of_a_replaced_root_makes_its_tab_the_active_tab() {
        let left = TabId::from("left");
        let right = TabId::from("right");
        let moved = clicked_viewport(&right, Some(&left), true);
        assert_eq!(moved.activate, Some(right.clone()));
        assert_eq!(
            moved.focused,
            (right.clone(), Some(right)),
            "the focus survives the activation it asked for"
        );
        let same = clicked_viewport(&left, Some(&left), true);
        assert_eq!(same.activate, None, "an active pane is left alone");
        assert_eq!(same.focused, (left.clone(), Some(left.clone())));
        let fresh = clicked_viewport(&left, None, true);
        assert_eq!(fresh.activate, Some(left));
    }

    #[test]
    fn a_side_viewport_beside_stock_content_never_steals_the_active_tab() {
        let left = TabId::from("left");
        let right = TabId::from("right");
        let side = clicked_viewport(&right, Some(&left), false);
        assert_eq!(side.activate, None);
        assert_eq!(side.focused, (right, Some(left)));
    }
}
