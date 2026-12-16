use std::sync::Arc;

use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::accesskit::{Action as A11yAction, NodeId, Role};
use gpui::{AnyWindowHandle, TestAppContext};

use super::support::settings_window;
use super::support::{AnyWindow, Browser, OpenWindow};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings};

#[derive(Clone, Debug)]
struct Spoken {
    node: NodeId,
    role: Role,
    label: String,
    presses: bool,
    selected: Option<bool>,
    disabled: bool,
    busy: bool,
    bounds: Option<gpui::accesskit::Rect>,
}

fn spoken(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Spoken> {
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    cx.run_until_parked();
    window.with_view(cx, |_, window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let tree = window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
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
            busy: data.is_busy(),
            bounds: data.bounds(),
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
    window.with_view(cx, |_, window, cx| {
        window.perform_a11y_action_for_tests(node, A11yAction::Click, cx)
    });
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
    let handle = settings_window(cx, shared);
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
    handle.with_view(cx, |view, _, cx| view.select(pane, cx));
    cx.run_until_parked();
    spoken(cx, handle.into())
}

#[gpui::test]
fn the_sidebar_speaks_its_rows_tiles_and_folders(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tile = titled(&browser, cx, "https://tile.example", "Tile Page");
    browser.set_pin(cx, &tile, Some(TabPin::TILE));
    let first = titled(&browser, cx, "https://one.example", "First Page");
    let second = titled(&browser, cx, "https://two.example", "Second Page");
    browser.create_group(cx, vec![first.clone(), second.clone()], "Kyrra");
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

    browser.split_tabs(
        cx,
        vec![first, second],
        ardia_state::model::Orientation::Horizontal,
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
fn launch_failed_offers_restart_only_with_a_relaunch_target(cx: &mut TestAppContext) {
    use crate::mock::HostCall;
    use crate::platform::Platform;
    use crate::window::page_overlays::{PageGone, PageOverlay, RESTART_ARDIA};

    for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
        let browser = Browser::open_on(cx, platform);
        let window = browser.handle.into();
        let tab = browser.active();
        let show = |cx: &mut TestAppContext, gone| {
            browser.host.set_page_overlay(
                tab.clone(),
                PageOverlay {
                    gone: Some(gone),
                    ..Default::default()
                },
            );
            spoken(cx, window)
        };
        let restart = |node: &Spoken| node.role == Role::Button && node.label == "Restart Ardia";

        let crashed = show(cx, PageGone::Crashed);
        assert!(browser.bounds(cx, "sad-tab").is_some());
        assert!(find(&crashed, Role::Button, "Reload").presses);
        assert!(!crashed.iter().any(restart));

        let manual = show(cx, PageGone::LaunchFailed { can_restart: false });
        assert!(!manual.iter().any(restart));
        press(cx, window, find(&manual, Role::Button, "Try Again").node);
        assert!(browser.host.take_calls().contains(&HostCall::Reload {
            tab: tab.clone(),
            hard: false,
        }));

        let ready = show(cx, PageGone::LaunchFailed { can_restart: true });
        assert!(find(&ready, Role::Button, "Try Again").presses);
        press(cx, window, find(&ready, Role::Button, "Restart Ardia").node);
        assert!(browser.host.take_calls().contains(&HostCall::AppCommand {
            window: browser.window.clone(),
            command: RESTART_ARDIA.into(),
        }));
        browser.remove_window(cx);
    }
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
    handle.with_view(cx, |view, window, cx| {
        assert!(view.search.read(cx).is_focused(window));
    });
}

#[gpui::test]
fn settings_navigation_exposes_selection_and_accepts_accessibility_presses(
    cx: &mut TestAppContext,
) {
    let window = settings(cx, |_| {}).into();
    let tree = spoken(cx, window);
    for pane in Pane::ALL {
        let item = find(&tree, Role::ListBoxOption, pane.label());
        assert!(item.presses);
        assert_eq!(item.selected, Some(pane == Pane::General));
    }
    press(cx, window, find(&tree, Role::ListBoxOption, "Tabs").node);
    let tree = spoken(cx, window);
    assert_eq!(
        find(&tree, Role::ListBoxOption, "Tabs").selected,
        Some(true)
    );
    assert_spoken(&tree, &[(Role::Button, "Media"), (Role::Button, "Links")]);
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
    let handle = settings(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("commandBarPlacement", "centredOnClick"),
            from_sync: false,
        });
    });
    handle
        .update(cx, |view, _, cx| view.select(Pane::Appearance, cx))
        .expect("open");
    cx.run_until_parked();
    assert_spoken(
        &spoken(cx, handle.into()),
        &[
            (Role::Switch, "Higher contrast sidebar text"),
            (Role::Button, "Interface size"),
            (Role::Button, "Toolbar"),
        ],
    );
    super::support::click_selector(cx, handle.into(), "settings-open:toolbar");
    assert_spoken(
        &spoken(cx, handle.into()),
        &[(Role::Switch, "Also center when clicking the address")],
    );
}

#[gpui::test]
fn tabs_settings_speak_like_the_old_app(cx: &mut TestAppContext) {
    let tree = settings_pane(cx, Pane::Tabs);
    assert_spoken(&tree, &[(Role::Switch, "Unread badges")]);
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
    window.with_view(cx, |_, window, _| {
        window.a11y_unspoken_clickables_for_tests()
    })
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
        handle.with_view(cx, |view, _, cx| view.select(pane, cx));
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
    handle.with_view(cx, |view, _, cx| {
        view.flow.mode = crate::onboarding::flow::SetupMode::Custom;
        view.flow.go_to(step, sub);
        cx.notify();
    });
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
fn assistive_tech_closes_the_window_with_its_close_caption_button(cx: &mut TestAppContext) {
    let _win = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Windows);
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let viewport = browser
        .handle
        .update(cx, |_, window, _| window.viewport_size())
        .expect("the window is open");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(
        gpui::point(viewport.width - gpui::px(1.0), gpui::px(1.0)),
        None,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    crate::sidebar::motion_clock::advance(
        crate::window::caption_drawer::OPEN_DURATION + std::time::Duration::from_millis(20),
    );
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
fn assistive_tech_close_on_little_ardia_asks_before_the_window_goes(cx: &mut TestAppContext) {
    let _win = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Windows);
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
    browser.update(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::Menu(Some((target, gpui::point(gpui::px(40.0), gpui::px(40.0))))),
            window,
            cx,
        )
    });
    browser.redraw(cx);
}

fn focus_menu_row(browser: &Browser, cx: &mut TestAppContext, title: &str) {
    let tree = spoken(cx, browser.handle.into());
    let row = find(&tree, Role::MenuItem, title).node;
    browser.update(cx, |_, window, cx| {
        window.perform_a11y_action_for_tests(row, A11yAction::Focus, cx)
    });
    cx.run_until_parked();
}

fn open_app_menu_with_settings_focused(browser: &Browser, cx: &mut TestAppContext) {
    open_menu(browser, cx, crate::msg::MenuTarget::App);
    focus_menu_row(browser, cx, "Settings…");
}

fn focus_is_in_the_window(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |_, window, cx| window.focused(cx).is_some())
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
    browser.update(cx, |_, window, _| {
        window.set_modifiers(gpui::Modifiers {
            alt: true,
            ..Default::default()
        });
        window.refresh();
    });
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
    let print = browser.drawn(cx, "menu-print");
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

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_uses_native_controls_without_touching_settings(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "ardia://design-system");
    let settings = browser.state().settings.clone();
    let window = browser.handle.into();
    let buttons = spoken(cx, window);
    assert!(browser.bounds(cx, "component-gallery").is_some());
    assert!(browser.bounds(cx, "web-placeholder").is_none());
    assert!(find(&buttons, Role::Button, "Save").presses);
    let labels = [
        "Cancel",
        "Save",
        "Remove",
        "View details",
        "Later",
        "Done",
        "Add",
    ];
    for label in labels {
        let item = find(&buttons, Role::Button, label);
        assert!(item.presses && !item.disabled, "{label}");
    }
    press(cx, window, find(&buttons, Role::Button, "Save").node);
    assert!(browser.bounds(cx, "gallery-activated").is_some());
    let buttons = spoken(cx, window);
    press(
        cx,
        window,
        find(&buttons, Role::RadioButton, "Disabled").node,
    );
    let disabled = spoken(cx, window);
    for label in labels {
        assert!(find(&disabled, Role::Button, label).disabled, "{label}");
    }
    press(
        cx,
        window,
        find(&disabled, Role::RadioButton, "Selection Controls").node,
    );
    assert!(browser.bounds(cx, "gallery-forms").is_some());
    let forms = spoken(cx, window);
    let target = if find(&forms, Role::RadioButton, "Dark").selected == Some(true) {
        "Light"
    } else {
        "Dark"
    };
    press(cx, window, find(&forms, Role::RadioButton, target).node);
    let changed = spoken(cx, window);
    assert_eq!(
        find(&changed, Role::RadioButton, target).selected,
        Some(true)
    );
    press(
        cx,
        window,
        find(&changed, Role::RadioButton, "Foundations").node,
    );
    assert!(browser.bounds(cx, "gallery-typography").is_some());
    for (label, selector) in [
        ("Colors", "gallery-colors"),
        ("Shape", "gallery-radius"),
        ("Spacing & Layout", "gallery-spacing"),
        ("Elevation", "gallery-elevation"),
        ("Materials", "gallery-materials"),
        ("Motion", "gallery-motion"),
        ("Iconography", "gallery-glyphs"),
        ("Typography", "gallery-typography"),
    ] {
        let current = spoken(cx, window);
        press(cx, window, find(&current, Role::RadioButton, label).node);
        assert!(browser.bounds(cx, selector).is_some(), "{label}");
        if label == "Colors" {
            assert!(browser.bounds(cx, "gallery-inventory").is_none());
            let colors = spoken(cx, window);
            press(
                cx,
                window,
                find(&colors, Role::Button, "Show all roles").node,
            );
            assert!(browser.bounds(cx, "gallery-inventory").is_some());
        }
        assert_eq!(
            find(&spoken(cx, window), Role::RadioButton, target).selected,
            Some(true)
        );
    }
    let current = spoken(cx, window);
    press(
        cx,
        window,
        find(&current, Role::RadioButton, "Components").node,
    );
    assert!(browser.bounds(cx, "gallery-forms").is_some());
    for (label, selector) in [
        ("Icon Buttons", "gallery-icons"),
        ("Inputs", "gallery-inputs"),
        ("Menus", "gallery-menus"),
        ("Lists", "gallery-lists"),
        ("Overlays", "gallery-surfaces"),
        ("Feedback", "gallery-feedback"),
        ("Badges & Keycaps", "gallery-badges"),
        ("Patterns", "gallery-sidebar"),
    ] {
        let current = spoken(cx, window);
        press(cx, window, find(&current, Role::RadioButton, label).node);
        assert!(browser.bounds(cx, selector).is_some(), "{label}");
    }
    assert!(browser.bounds(cx, "gallery-sidebar").is_some());
    let sidebar = spoken(cx, window);
    let up = "Scroll up to the selected tab";
    let down = "Scroll down to the selected tab";
    assert!(find(&sidebar, Role::Button, down).presses);
    press(cx, window, find(&sidebar, Role::Button, up).node);
    let sidebar = spoken(cx, window);
    assert_eq!(sidebar.iter().filter(|item| item.label == down).count(), 2);
    press(cx, window, find(&sidebar, Role::Button, "Pin example").node);
    let pinned = spoken(cx, window);
    assert!(find(&pinned, Role::Button, "Unpin example").presses);
    assert!(browser.state().tab(tab.as_str()).unwrap().pin.is_none());
    for (label, selector) in [
        ("Site Controls", "gallery-site"),
        ("Toolbar", "gallery-toolbar"),
        ("Settings", "gallery-settings"),
        ("Onboarding", "gallery-onboarding"),
    ] {
        let current = spoken(cx, window);
        press(cx, window, find(&current, Role::RadioButton, label).node);
        assert!(browser.bounds(cx, selector).is_some(), "{label}");
        find(&spoken(cx, window), Role::CheckBox, "Liquid Glass");
    }
    let current = spoken(cx, window);
    press(
        cx,
        window,
        find(&current, Role::RadioButton, "Components").node,
    );
    let current = spoken(cx, window);
    press(
        cx,
        window,
        find(&current, Role::RadioButton, "Buttons").node,
    );
    let buttons = spoken(cx, window);
    press(
        cx,
        window,
        find(&buttons, Role::Button, "Reset examples").node,
    );
    assert!(browser.bounds(cx, "gallery-activated").is_none());
    assert_eq!(browser.active(), tab);
    assert!(Arc::ptr_eq(&settings, &browser.state().settings));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_glass_is_a_global_preview_and_falls_back_in_high_contrast(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "ardia://design-system#glass");
    let settings = browser.state().settings.clone();
    let window = browser.handle.into();
    let tree = spoken(cx, window);
    assert!(
        !tree
            .iter()
            .any(|node| node.role == Role::Button && node.label == "Liquid Glass")
    );
    assert_eq!(
        find(&tree, Role::RadioButton, "Toolbar").selected,
        Some(true)
    );
    find(&tree, Role::CheckBox, "Liquid Glass");
    press(cx, window, find(&tree, Role::RadioButton, "Sidebar").node);
    let sidebar = spoken(cx, window);
    press(cx, window, find(&sidebar, Role::Button, "Pin example").node);
    let pinned = spoken(cx, window);
    press(cx, window, find(&pinned, Role::RadioButton, "Toolbar").node);
    let buttons = spoken(cx, window);
    press(
        cx,
        window,
        find(&buttons, Role::RadioButton, "Sidebar").node,
    );
    let sidebar = spoken(cx, window);
    assert!(find(&sidebar, Role::Button, "Unpin example").presses);
    press(
        cx,
        window,
        find(&sidebar, Role::CheckBox, "High contrast").node,
    );
    let contrast = spoken(cx, window);
    assert!(find(&contrast, Role::CheckBox, "Liquid Glass").disabled);
    assert!(browser.bounds(cx, "gallery-glass-fallback").is_some());
    assert!(browser.state().tab(tab.as_str()).unwrap().pin.is_none());
    assert!(Arc::ptr_eq(&settings, &browser.state().settings));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_site_panel_switches_material_and_keeps_actions_local(cx: &mut TestAppContext) {
    use super::support::MacGlass;
    let browser = Browser::open(cx);
    let window = browser.handle.into();
    gpui::VisualTestContext::from_window(window, cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    let tab = browser.new_tab(cx, "ardia://design-system#glass");
    let settings = browser.state().settings.clone();
    let tree = spoken(cx, window);
    press(
        cx,
        window,
        find(&tree, Role::RadioButton, "Site Controls").node,
    );
    let site = spoken(cx, window);
    let panel = browser.bounds(cx, "site-controls").unwrap();
    let stage = browser.bounds(cx, "gallery-site-backdrop").unwrap();
    assert!((panel.center().x - stage.center().x).abs() < gpui::px(1.));
    let has_glass = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, _| {
                let scale = window.scale_factor();
                window
                    .rendered_scene()
                    .liquid_glass_regions
                    .iter()
                    .any(|region| {
                        (region.bounds.size.width.0 - f32::from(panel.size.width) * scale).abs()
                            < 1.
                            && (region.bounds.size.height.0 - f32::from(panel.size.height) * scale)
                                .abs()
                                < 1.
                    })
            })
            .unwrap()
    };
    assert!(has_glass(cx));
    press(cx, window, find(&site, Role::CheckBox, "Liquid Glass").node);
    let classic = spoken(cx, window);
    assert!(!has_glass(cx));
    assert_eq!(browser.bounds(cx, "site-controls").unwrap(), panel);
    press(cx, window, find(&classic, Role::Button, "Camera: Ask").node);
    let choices = spoken(cx, window);
    assert_spoken(
        &choices,
        &[(Role::MenuItem, "Allowed"), (Role::MenuItem, "Blocked")],
    );
    browser.click(cx, "menu-site-choice:camera:allow");
    assert!(browser.bounds(cx, "context-menu").is_none());
    let changed = spoken(cx, window);
    find(&changed, Role::Button, "Camera: Allowed");
    press(
        cx,
        window,
        find(&changed, Role::Button, "More Site Controls").node,
    );
    assert!(browser.bounds(cx, "menu-site-zoom").is_some());
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "context-menu").is_none());
    assert_eq!(browser.active(), tab);
    assert!(Arc::ptr_eq(&settings, &browser.state().settings));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_loading_preserves_button_geometry_and_blocks_activation(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "ardia://design-system#buttons");
    let window: AnyWindowHandle = browser.handle.into();
    let scale = window
        .update(cx, |_, window, _| window.scale_factor())
        .unwrap();
    for (section, labels) in [
        (
            "Buttons",
            &[
                "Cancel",
                "Save",
                "Remove",
                "View details",
                "Later",
                "Done",
                "Add",
                "Open a tab or file",
                "Dictate",
                "Go",
            ][..],
        ),
        (
            "Icon Buttons",
            &["History", "Bookmark", "Pinned", "Play", "Preferences · XS"][..],
        ),
    ] {
        let tree = spoken(cx, window);
        press(cx, window, find(&tree, Role::RadioButton, section).node);
        let rest = spoken(cx, window);
        press(cx, window, find(&rest, Role::RadioButton, "Loading").node);
        let loading = spoken(cx, window);
        for label in labels {
            let original = find(&rest, Role::Button, label);
            let item = find(&loading, Role::Button, label);
            assert!(
                original.presses && !original.busy && !original.disabled,
                "{label}"
            );
            assert!(item.busy && item.disabled && !item.presses, "{label}");
            assert_eq!(item.bounds, original.bounds, "{label}");
            let rect = item.bounds.unwrap();
            let center = gpui::point(
                gpui::px((rect.x0 + rect.x1) as f32 / (2. * scale)),
                gpui::px((rect.y0 + rect.y1) as f32 / (2. * scale)),
            );
            browser.click_at(cx, center);
            assert!(browser.bounds(cx, "gallery-activated").is_none(), "{label}");
        }
        press(
            cx,
            window,
            find(&loading, Role::RadioButton, "Disabled").node,
        );
        let disabled = spoken(cx, window);
        for label in labels {
            let item = find(&disabled, Role::Button, label);
            assert!(item.disabled && !item.busy, "{label}");
        }
        press(
            cx,
            window,
            find(&disabled, Role::RadioButton, "Enabled").node,
        );
        let enabled = spoken(cx, window);
        let item = find(&enabled, Role::Button, labels[0]);
        press(cx, window, item.node);
        assert!(browser.bounds(cx, "gallery-activated").is_some());
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_select_commits_and_cancels_without_reflow(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "ardia://design-system#menus");
    let window = browser.handle.into();
    let trigger = |cx: &mut TestAppContext| {
        let tree = spoken(cx, window);
        press(cx, window, find(&tree, Role::Button, "Standard").node);
    };
    let before = browser.bounds(cx, "gallery-menus").unwrap();
    trigger(cx);
    assert_eq!(browser.bounds(cx, "gallery-menus"), Some(before));
    let menu = spoken(cx, window);
    assert_eq!(
        find(&menu, Role::MenuItem, "Automatic").selected,
        Some(true)
    );
    browser.keys(cx, "down enter");
    assert!(browser.bounds(cx, "select-panel").is_none());
    trigger(cx);
    assert_eq!(
        find(&spoken(cx, window), Role::MenuItem, "Always").selected,
        Some(true)
    );
    browser.keys(cx, "down escape");
    assert!(browser.bounds(cx, "select-panel").is_none());
    trigger(cx);
    assert_eq!(
        find(&spoken(cx, window), Role::MenuItem, "Always").selected,
        Some(true)
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_multiple_select_keeps_the_menu_open(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "ardia://design-system#settings");
    let window = browser.handle.into();
    let tree = spoken(cx, window);
    press(cx, window, find(&tree, Role::Button, "Notifications").node);
    for label in ["Mentions", "Replies"] {
        let menu = spoken(cx, window);
        press(cx, window, find(&menu, Role::MenuItem, label).node);
    }
    let menu = spoken(cx, window);
    for label in ["Mentions", "Replies"] {
        assert_eq!(find(&menu, Role::MenuItem, label).selected, Some(true));
    }
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "select-panel").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn component_gallery_navigation_disables_only_the_arrow_at_the_boundary(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "ardia://design-system#glass");
    let window = browser.handle.into();
    let previous = "Previous page";
    let next = "Next page";
    for (label, disabled) in [
        (previous, [true, false]),
        (next, [false, false]),
        (next, [false, true]),
        (previous, [false, false]),
    ] {
        let tree = spoken(cx, window);
        let arrow = find(&tree, Role::Button, label);
        assert!(arrow.presses && !arrow.disabled);
        press(cx, window, arrow.node);
        let updated = spoken(cx, window);
        assert_eq!(
            [previous, next].map(|name| find(&updated, Role::Button, name).disabled),
            disabled
        );
    }
    assert_eq!(browser.active(), tab);
}
