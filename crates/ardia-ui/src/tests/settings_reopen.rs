use gpui::{TestAppContext, VisualTestContext};

use super::support::{OpenWindow, click_selector as click, open_settings as settings};
use crate::UiHost;
use crate::settings::rows::Pane;
use crate::tests::usage_sharing::Sharing;

fn bounds(
    cx: &mut TestAppContext,
    window: gpui::AnyWindowHandle,
    selector: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    visual.debug_bounds(selector)
}

#[gpui::test]
fn settings_brought_forward_after_being_left_drops_the_old_search(cx: &mut TestAppContext) {
    use crate::tests::support::{activate, bring_forward, other_window};
    let (_, handle) = settings(cx);
    let browser = other_window(cx);
    let search =
        |cx: &mut TestAppContext| handle.read_view(cx, |view, cx| view.search_text(cx).to_owned());
    let type_search = |cx: &mut TestAppContext, text: &str| {
        click(cx, handle.into(), "settings-search");
        cx.simulate_input(handle.into(), text);
        cx.run_until_parked();
    };
    activate(cx, handle.into());
    type_search(cx, "borderless");

    assert!(bring_forward(cx, handle.into()));
    assert_eq!(
        search(cx),
        "borderless",
        "asking for Settings while it is in front and in use keeps the search"
    );
    assert!(bounds(cx, handle.into(), "settings-pane:General").is_none());

    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(search(cx), "");
    assert!(bounds(cx, handle.into(), "settings-pane:General").is_some());
    assert_eq!(cx.update(|cx| cx.active_window()), Some(handle.into()));
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-z"));
    cx.run_until_parked();
    assert_eq!(search(cx), "", "undo can't bring a cleared search back");

    type_search(cx, "dark");
    activate(cx, browser);
    activate(cx, handle.into());
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(
        search(cx),
        "",
        "Settings made key again by coming back to Ardia still counts as left"
    );

    type_search(cx, "tab");
    activate(cx, browser);
    activate(cx, handle.into());
    cx.simulate_input(handle.into(), "s");
    cx.run_until_parked();
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(
        search(cx),
        "tabs",
        "typing after coming back puts it in use"
    );

    cx.update(|cx| handle.with_view(cx, |_, window, _| window.remove_window()));
    cx.run_until_parked();
    assert!(!bring_forward(cx, handle.into()));
}

#[gpui::test]
fn settings_used_again_after_coming_back_keeps_its_search(cx: &mut TestAppContext) {
    use crate::tests::support::{activate, bring_forward, chord, other_window};
    let (_, handle) = settings(cx);
    let browser = other_window(cx);
    let search =
        |cx: &mut TestAppContext| handle.read_view(cx, |view, cx| view.search_text(cx).to_owned());
    let leave_and_return = |cx: &mut TestAppContext| {
        activate(cx, browser);
        activate(cx, handle.into());
    };
    activate(cx, handle.into());
    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), "dark");
    cx.run_until_parked();
    handle.with_view(cx, |view, _, cx| view.select(Pane::Profiles, cx));
    click(cx, handle.into(), "profile-name");

    leave_and_return(cx);
    cx.simulate_input(handle.into(), "x");
    cx.run_until_parked();
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(search(cx), "dark", "typing in another field puts it in use");

    leave_and_return(cx);
    click(cx, handle.into(), "profile-name");
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(search(cx), "dark", "a click puts it in use");
    cx.simulate_keystrokes(handle.into(), &chord("cmd-,"));
    cx.run_until_parked();
    assert_eq!(search(cx), "dark", "⌘, in Settings while in use keeps it");

    leave_and_return(cx);
    cx.simulate_keystrokes(handle.into(), &chord("cmd-,"));
    cx.run_until_parked();
    assert_eq!(
        search(cx),
        "",
        "⌘, in a Settings window that was left clears it, and isn't use"
    );

    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), "dark");
    cx.run_until_parked();
    leave_and_return(cx);
    cx.simulate_keystrokes(handle.into(), &chord("cmd-alt-shift-j"));
    cx.run_until_parked();
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(
        search(cx),
        "",
        "a command chord the window sees isn't typing"
    );
}

#[gpui::test]
fn undo_cannot_bring_back_a_search_cleared_on_reopen(cx: &mut TestAppContext) {
    use crate::tests::support::{activate, bring_forward, chord, other_window};
    let (_, handle) = settings(cx);
    let browser = other_window(cx);
    let texts = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, cx| {
            (
                view.search_text(cx).to_owned(),
                view.shortcut_search_text(cx).to_owned(),
            )
        })
    };
    activate(cx, handle.into());
    click(cx, handle.into(), "settings-pane:Shortcuts");
    click(cx, handle.into(), "shortcuts-search");
    cx.simulate_input(handle.into(), "tab");
    cx.run_until_parked();
    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(texts(cx), (String::new(), String::new()));
    cx.simulate_keystrokes(handle.into(), &chord("cmd-z"));
    cx.run_until_parked();
    assert_eq!(texts(cx), (String::new(), String::new()));

    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), "dark");
    cx.simulate_keystrokes(handle.into(), &chord("cmd-a"));
    cx.simulate_keystrokes(handle.into(), "backspace");
    cx.run_until_parked();
    assert_eq!(texts(cx), (String::new(), String::new()));
    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    cx.simulate_keystrokes(handle.into(), &chord("cmd-z"));
    cx.run_until_parked();
    assert_eq!(
        texts(cx),
        (String::new(), String::new()),
        "a search emptied by hand before leaving stays empty"
    );
}

#[gpui::test]
fn a_switch_flipped_mid_search_keeps_the_search_until_settings_is_left_and_reopened(
    cx: &mut TestAppContext,
) {
    use crate::tests::support::{activate, bring_forward, other_window};
    let sharing = super::usage_sharing::sharing_on("settings-reopen-clears-search");
    let (host, handle) = settings(cx);
    let browser = other_window(cx);
    activate(cx, handle.into());
    click(cx, handle.into(), "settings-pane:Shortcuts");
    click(cx, handle.into(), "shortcuts-search");
    cx.simulate_input(handle.into(), "tab");
    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), "outlines");
    cx.run_until_parked();
    click(
        cx,
        handle.into(),
        "settings-result:appearance.elementOutlines",
    );
    assert!(host.store().snapshot().settings.element_outlines);
    click(cx, handle.into(), "toggle:elementOutlines");
    assert!(!host.store().snapshot().settings.element_outlines);
    let texts = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, cx| {
            (
                view.search_text(cx).to_owned(),
                view.shortcut_search_text(cx).to_owned(),
            )
        })
    };
    assert_eq!(texts(cx), ("outlines".to_owned(), "tab".to_owned()));
    assert!(bounds(cx, handle.into(), "settings-pane:General").is_none());
    let _ = sharing.taken();
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(texts(cx), ("outlines".to_owned(), "tab".to_owned()));
    assert_eq!(sharing.take_one("settings_reopens_cleared_search"), 0);

    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(texts(cx), (String::new(), String::new()));
    assert!(bounds(cx, handle.into(), "settings-pane:General").is_some());
    let counted = sharing.taken();
    assert_eq!(
        Sharing::count_of(&counted, "settings_reopens_cleared_search"),
        1
    );
    assert_eq!(Sharing::count_of(&counted, "settings_searches_dropped"), 0);
    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(sharing.take_one("settings_reopens_cleared_search"), 0);

    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), "outlines");
    cx.run_until_parked();
    cx.update(|cx| crate::settings::request_pane(Pane::Shortcuts, cx));
    cx.run_until_parked();
    assert_eq!(texts(cx), (String::new(), String::new()));
    let counted = sharing.taken();
    assert_eq!(Sharing::count_of(&counted, "settings_searches_dropped"), 1);
    assert_eq!(
        Sharing::count_of(&counted, "settings_reopens_cleared_search"),
        0
    );
}
