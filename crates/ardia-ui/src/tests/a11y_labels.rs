use std::sync::Arc;

use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::accesskit::{Action as A11yAction, NodeId, Role};
use gpui::{AnyWindowHandle, TestAppContext};

use super::support::Browser;
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

#[derive(Clone, Debug)]
struct Spoken {
    node: NodeId,
    role: Role,
    label: String,
    presses: bool,
    selected: Option<bool>,
    disabled: bool,
}

fn spoken(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Spoken> {
    window
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("the window is open");
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            cx.refresh_windows();
        })
        .expect("the window is open");
    cx.run_until_parked();
    let tree = window
        .update(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("the window is open")
        .expect("an accessibility tree once assistive technology is active");
    tree.nodes
        .iter()
        .map(|(node, data)| Spoken {
            node: *node,
            role: data.role(),
            label: data.label().unwrap_or_default().to_owned(),
            presses: data.supports_action(A11yAction::Click),
            selected: data.is_selected(),
            disabled: data.is_disabled(),
        })
        .collect()
}

fn missing(tree: &[Spoken], expected: &[(Role, &str)]) -> Vec<String> {
    expected
        .iter()
        .filter(|(role, label)| {
            !tree
                .iter()
                .any(|node| node.role == *role && node.label == *label)
        })
        .map(|(role, label)| format!("{role:?} {label:?}"))
        .collect()
}

fn assert_spoken(tree: &[Spoken], expected: &[(Role, &str)]) {
    let gone = missing(tree, expected);
    assert!(
        gone.is_empty(),
        "missing from the accessibility tree: {gone:#?}\nshown: {:#?}",
        tree.iter()
            .filter(|node| !node.label.is_empty())
            .map(|node| format!("{:?} {:?}", node.role, node.label))
            .collect::<Vec<_>>()
    );
}

fn find<'a>(tree: &'a [Spoken], role: Role, label: &str) -> &'a Spoken {
    tree.iter()
        .find(|node| node.role == role && node.label == label)
        .unwrap_or_else(|| panic!("{role:?} {label:?} is in the accessibility tree"))
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, node: NodeId) {
    window
        .update(cx, |_, window, cx| {
            window.perform_a11y_action_for_tests(node, A11yAction::Click, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
}

fn titled(browser: &Browser, cx: &mut TestAppContext, url: &str, title: &str) -> TabId {
    let tab = browser.new_tab(cx, url);
    browser.act(
        cx,
        Action::RenameTab {
            tab: tab.clone(),
            title: Some(title.to_owned()),
        },
    );
    tab
}

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> gpui::WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    prepare(&host);
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
}

fn settings_pane(cx: &mut TestAppContext, pane: Pane) -> Vec<Spoken> {
    settings_pane_with(cx, pane, |_| {})
}

fn settings_pane_with(
    cx: &mut TestAppContext,
    pane: Pane,
    prepare: impl FnOnce(&MockUiHost),
) -> Vec<Spoken> {
    let handle = settings(cx, prepare);
    handle
        .update(cx, |view, _, cx| view.select(pane, cx))
        .expect("open");
    cx.run_until_parked();
    spoken(cx, handle.into())
}

#[gpui::test]
fn the_sidebar_speaks_its_rows_tiles_and_folders(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tile = titled(&browser, cx, "https://tile.example", "Tile Page");
    browser.act(
        cx,
        Action::SetPin {
            tab: tile,
            pin: Some(TabPin::TILE),
        },
    );
    let first = titled(&browser, cx, "https://one.example", "First Page");
    let second = titled(&browser, cx, "https://two.example", "Second Page");
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![first.clone(), second.clone()],
            name: "Kyrra".into(),
        },
    );
    titled(&browser, cx, "https://three.example", "Third Page");
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    assert_spoken(
        &tree,
        &[
            (Role::Button, "Tile Page"),
            (Role::Button, "First Page"),
            (Role::Button, "Second Page"),
            (Role::Button, "Third Page"),
            (Role::Button, "Kyrra"),
        ],
    );
    let third = find(&tree, Role::Button, "Third Page");
    assert_eq!(third.selected, Some(true), "the active row says so");
    assert!(third.presses, "rows answer AXPress");

    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first, second],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.settle_rows(cx);
    let tree = spoken(cx, browser.handle.into());
    assert_spoken(
        &tree,
        &[(Role::Button, "First Page"), (Role::Button, "Second Page")],
    );
}

#[gpui::test]
fn pressing_a_row_through_assistive_technology_selects_its_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = titled(&browser, cx, "https://one.example", "First Page");
    titled(&browser, cx, "https://two.example", "Second Page");
    browser.settle_rows(cx);
    let tree = spoken(cx, browser.handle.into());
    let row = find(&tree, Role::Button, "First Page").node;
    press(cx, browser.handle.into(), row);
    assert_eq!(browser.active(), first);
}

#[gpui::test]
fn the_command_bar_speaks_its_results(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "example");
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    assert!(
        tree.iter().any(|node| node.role == Role::ListBox),
        "the results are a list box"
    );
    assert!(
        tree.iter()
            .any(|node| node.role == Role::ListBoxOption && !node.label.is_empty()),
        "each result is a labelled option"
    );
    assert!(
        tree.iter()
            .any(|node| node.role == Role::ListBoxOption && node.selected == Some(true)),
        "the highlighted result is selected"
    );
}

#[gpui::test]
fn settings_slash_hint_focuses_search_on_accessibility_press(cx: &mut TestAppContext) {
    let handle = settings(cx, |_| {});
    let tree = spoken(cx, handle.into());
    assert_spoken(&tree, &[(Role::TextInput, "Search")]);
    let hint = find(&tree, Role::Button, "Focus Settings search");
    assert!(hint.presses);
    press(cx, handle.into(), hint.node);
    handle
        .update(cx, |view, window, cx| {
            assert!(view.search.read(cx).is_focused(window));
        })
        .expect("settings open");
}

#[gpui::test]
fn general_settings_toggles_carry_their_row_titles(cx: &mut TestAppContext) {
    let tree = settings_pane(cx, Pane::General);
    assert_spoken(
        &tree,
        &[
            (Role::Switch, "Separate folder for each profile"),
            (Role::Switch, "Ask where to save each file"),
            (Role::Switch, crate::settings::data::SHARING_TOGGLE),
        ],
    );
}

#[gpui::test]
fn appearance_settings_speak_like_the_old_app(cx: &mut TestAppContext) {
    let tree = settings_pane_with(cx, Pane::Appearance, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("commandBarPlacement", "centredOnClick"),
            from_sync: false,
        });
    });
    assert_spoken(
        &tree,
        &[
            (Role::Switch, "Higher contrast sidebar text"),
            (
                Role::Switch,
                "Clicking the address opens it in the center too",
            ),
            (Role::Button, "Interface size"),
        ],
    );
}

#[gpui::test]
fn tabs_settings_speak_like_the_old_app(cx: &mut TestAppContext) {
    let tree = settings_pane(cx, Pane::Tabs);
    assert_spoken(&tree, &[(Role::Switch, "Badges")]);
}

#[gpui::test]
fn every_settings_toggle_is_labelled(cx: &mut TestAppContext) {
    for pane in [
        Pane::General,
        Pane::Tabs,
        Pane::Appearance,
        Pane::Profiles,
        Pane::Automations,
        Pane::Advanced,
    ] {
        let tree = settings_pane(cx, pane);
        let unlabelled: Vec<_> = tree
            .iter()
            .filter(|node| node.role == Role::Switch && node.label.is_empty())
            .collect();
        assert!(
            unlabelled.is_empty(),
            "{pane:?} has unlabelled switches: {unlabelled:#?}"
        );
    }
}

#[gpui::test]
fn text_fields_say_what_they_are_for(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    let tree = spoken(cx, browser.handle.into());
    assert!(
        tree.iter().any(
            |node| matches!(node.role, Role::TextInput | Role::SearchInput)
                && node.label == "Search or enter address"
        ),
        "the command bar field is labelled: {:#?}",
        tree.iter()
            .filter(|node| matches!(node.role, Role::TextInput | Role::SearchInput))
            .collect::<Vec<_>>()
    );
}

#[gpui::test]
fn controls_the_ui_disables_say_they_are_disabled(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    let back = tree
        .iter()
        .find(|node| node.role == Role::Button && node.label.starts_with("Go Back"))
        .expect("the Back button is in the accessibility tree");
    assert!(
        back.disabled,
        "a tab with no history has a disabled Back button"
    );
    let tab = find(&tree, Role::Button, "New Tab");
    assert!(
        !tab.disabled,
        "an enabled control never says it is disabled"
    );
}

fn unspoken(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    spoken(cx, window);
    window
        .update(cx, |_, window, _| {
            window.a11y_unspoken_clickables_for_tests()
        })
        .expect("the window is open")
}

#[gpui::test]
fn nothing_clickable_is_hidden_from_assistive_technology(cx: &mut TestAppContext) {
    let mut hidden = Vec::new();
    let browser = Browser::open(cx);
    titled(&browser, cx, "https://one.example", "First Page");
    browser.redraw(cx);
    hidden.extend(unspoken(cx, browser.handle.into()));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "example");
    hidden.extend(unspoken(cx, browser.handle.into()));
    for pane in [
        Pane::General,
        Pane::Tabs,
        Pane::Appearance,
        Pane::Profiles,
        Pane::Automations,
        Pane::Shortcuts,
        Pane::Plugins,
        Pane::Advanced,
    ] {
        let handle = settings(cx, |_| {});
        handle
            .update(cx, |view, _, cx| view.select(pane, cx))
            .expect("open");
        cx.run_until_parked();
        hidden.extend(unspoken(cx, handle.into()));
    }
    assert!(
        hidden.is_empty(),
        "clickable elements with no role or label: {hidden:#?}"
    );
}

fn onboarding_at(
    cx: &mut TestAppContext,
    step: crate::onboarding::Step,
    sub: usize,
) -> Vec<Spoken> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| crate::open_onboarding_window(shared, cx))
        .expect("onboarding opens")
        .downcast::<crate::onboarding::OnboardingWindowView>()
        .expect("an onboarding window");
    cx.run_until_parked();
    handle
        .update(cx, |view, _, cx| {
            view.flow.mode = crate::onboarding::flow::SetupMode::Custom;
            view.flow.go_to(step, sub);
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    spoken(cx, handle.into())
}

#[gpui::test]
fn onboarding_speaks_like_the_old_app(cx: &mut TestAppContext) {
    use crate::onboarding::Step;
    let intro = onboarding_at(cx, Step::Intro, 0);
    assert_spoken(&intro, &[(Role::Group, crate::onboarding::intro::WORDMARK)]);
    let source = onboarding_at(cx, Step::Source, 0);
    assert!(find(&source, Role::Button, "Back").disabled);
    assert_spoken(
        &source,
        &[
            (Role::RadioGroup, "Setup mode"),
            (Role::RadioButton, "Quick setup"),
            (Role::RadioButton, "Custom setup"),
        ],
    );
    let layout = onboarding_at(cx, Step::Layout, 0);
    assert!(!find(&layout, Role::Button, "Back").disabled);
    assert_spoken(
        &layout,
        &[(Role::Button, "Continue"), (Role::Button, "Back")],
    );
    assert!(
        layout
            .iter()
            .any(|node| node.role == Role::RadioButton && !node.label.is_empty()),
        "the layout choices are labelled radios"
    );
    let search = onboarding_at(cx, Step::SearchPrivacy, 0);
    assert_spoken(&search, &[(Role::RadioGroup, "Search engine")]);
}

#[gpui::test]
#[cfg(target_os = "windows")]
fn assistive_tech_closes_the_window_with_its_close_caption_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    let close = find(&tree, Role::Button, "Close").node;
    browser.host.take_calls();
    press(cx, browser.handle.into(), close);
    let calls = browser.host.take_calls();
    assert!(
        calls.iter().any(
            |call| matches!(call, crate::mock::HostCall::CloseWindow(window) if window == &browser.window)
        ),
        "pressing Close the way a screen reader does closes the window: {calls:?}"
    );
}

#[gpui::test]
#[cfg(target_os = "windows")]
fn assistive_tech_close_on_little_ardia_asks_before_the_window_goes(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            crate::open_little_ardia_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: id.clone(),
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens");
    cx.run_until_parked();
    let tree = spoken(cx, handle);
    let close = find(&tree, Role::Button, "Close").node;
    host.take_calls();
    press(cx, handle, close);
    let calls = host.take_calls();
    assert!(
        calls.iter().any(
            |call| matches!(call, crate::mock::HostCall::CloseWindow(window) if window == &id)
        ),
        "Close asks the host, which can hold the window while a page asks to leave: {calls:?}"
    );
}

fn open_menu(browser: &Browser, cx: &mut TestAppContext, target: crate::msg::MenuTarget) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                crate::msg::Msg::Menu(Some((target, gpui::point(gpui::px(40.0), gpui::px(40.0))))),
                window,
                cx,
            )
        })
        .expect("the window is open");
    browser.redraw(cx);
}

fn focus_menu_row(browser: &Browser, cx: &mut TestAppContext, title: &str) {
    let tree = spoken(cx, browser.handle.into());
    let row = find(&tree, Role::MenuItem, title).node;
    browser
        .handle
        .update(cx, |_, window, cx| {
            window.perform_a11y_action_for_tests(row, A11yAction::Focus, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
}

fn open_app_menu_with_settings_focused(browser: &Browser, cx: &mut TestAppContext) {
    open_menu(browser, cx, crate::msg::MenuTarget::App);
    focus_menu_row(browser, cx, "Settings…");
}

fn focus_is_in_the_window(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |_, window, cx| window.focused(cx).is_some())
        .expect("the window is open")
}

fn press_enter(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "enter");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a keystroke"),
    });
    cx.run_until_parked();
}

fn settings_opened(calls: &[crate::mock::HostCall]) -> usize {
    calls
        .iter()
        .filter(|call| {
            matches!(
                call,
                crate::mock::HostCall::Utility(crate::UtilityWindowKind::Settings)
            )
        })
        .count()
}

#[gpui::test]
fn enter_on_a_focused_menu_row_runs_that_row_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_app_menu_with_settings_focused(&browser, cx);
    browser.host.take_calls();
    press_enter(&browser, cx);
    let calls = browser.host.take_calls();
    assert_eq!(
        settings_opened(&calls),
        1,
        "a full Enter press on the focused Settings row opens Settings exactly once: {calls:?}"
    );
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(menu.is_none(), "and closes the menu: {menu:?}");
}

#[gpui::test]
fn arrows_after_a_row_took_focus_run_the_row_they_reach(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_app_menu_with_settings_focused(&browser, cx);
    browser.keys(cx, "up");
    browser.host.take_calls();
    press_enter(&browser, cx);
    let calls = browser.host.take_calls();
    assert!(
        calls.iter().any(|call| {
            matches!(
                call,
                crate::mock::HostCall::PageCommand {
                    command: crate::PageCommand::Print,
                    ..
                }
            )
        }),
        "Up from the focused Settings row steps to Print, the row above it, and Enter runs it: {calls:?}"
    );
    assert_eq!(
        settings_opened(&calls),
        0,
        "not the row that had focus: {calls:?}"
    );
}

#[gpui::test]
fn alt_enter_on_a_focused_row_runs_the_alternate_alt_shows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    open_menu(&browser, cx, crate::msg::MenuTarget::Tab(tab));
    focus_menu_row(&browser, cx, "Copy Link");
    browser
        .handle
        .update(cx, |_, window, _| {
            window.set_modifiers(gpui::Modifiers {
                alt: true,
                ..Default::default()
            });
            window.refresh();
        })
        .expect("the window is open");
    browser.redraw(cx);
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(
        menu.is_some(),
        "holding Alt swaps the focused row to its alternate without closing the menu"
    );
    browser.keys(cx, "alt-enter");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        copied.as_deref().is_some_and(
            |text| text.starts_with('[') && text.ends_with("(https://example.com/docs/start)")
        ),
        "Alt+Enter on the focused Copy Link row copies the Markdown link: {copied:?}"
    );
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(menu.is_none(), "and closes the menu: {menu:?}");
}

#[gpui::test]
fn enter_on_a_focused_back_row_keeps_the_app_menu_open_and_focused(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_resize(gpui::size(gpui::px(300.0), gpui::px(700.0)));
    browser.redraw(cx);
    open_menu(&browser, cx, crate::msg::MenuTarget::App);
    browser.keys(cx, "up");
    browser.keys(cx, "up");
    browser.keys(cx, "right");
    assert!(
        browser.bounds(cx, "menu-back:1").is_some(),
        "Help sits on the app menu in a 300 px window, so it offers Back"
    );
    focus_menu_row(&browser, cx, "Back");
    press_enter(&browser, cx);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "context-submenu").is_none(),
        "Enter on the focused Back row closes Help"
    );
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(
        matches!(menu, Some((crate::msg::MenuTarget::App, _))),
        "and leaves the app menu open: {menu:?}"
    );
    assert!(
        focus_is_in_the_window(&browser, cx),
        "with the keyboard still on the menu"
    );
    browser.keys(cx, "down");
    browser.host.take_calls();
    press_enter(&browser, cx);
    let calls = browser.host.take_calls();
    assert!(
        calls.iter().any(|call| {
            matches!(call, crate::mock::HostCall::AppCommand { command, .. } if command == "std:quit:")
        }),
        "Down from Help steps to Quit, so the arrows still drive the parent menu: {calls:?}"
    );
}

#[gpui::test]
fn hovering_a_row_after_another_took_focus_runs_the_hovered_row(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_app_menu_with_settings_focused(&browser, cx);
    let print = browser
        .bounds(cx, "menu-print")
        .expect("the app menu lists Print");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(print.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.host.take_calls();
    press_enter(&browser, cx);
    let calls = browser.host.take_calls();
    assert!(
        calls.iter().any(|call| {
            matches!(
                call,
                crate::mock::HostCall::PageCommand {
                    command: crate::PageCommand::Print,
                    ..
                }
            )
        }),
        "Enter runs Print, the row the pointer highlights: {calls:?}"
    );
    assert_eq!(
        settings_opened(&calls),
        0,
        "not Settings, the row that held focus before the hover: {calls:?}"
    );
}
