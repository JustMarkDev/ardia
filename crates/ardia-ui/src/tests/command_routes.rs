use ardia_state::commands::Command;
use ardia_state::model::{TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::NewTabTarget;
use ardia_state::{Action, TabId};
use gpui::TestAppContext;

use super::support::{Browser, apply_settings as settings};
use crate::host::DevToolsPanel;
use crate::mock::HostCall;
use crate::msg::RenameTarget;
use crate::window::command_home::{CommandHome, home};

fn run(browser: &Browser, cx: &mut TestAppContext, id: &str) {
    browser.update(cx, |view, window, cx| view.run_command(id, window, cx));
    cx.run_until_parked();
}

fn app_commands_sent(browser: &Browser) -> Vec<String> {
    browser
        .host
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::AppCommand { command, .. } => Some(command),
            _ => None,
        })
        .collect()
}

const COMMAND_SHARDS: usize = 8;

fn commands_in_shard(shard: usize) -> impl Iterator<Item = Command> {
    Command::ALL
        .iter()
        .copied()
        .enumerate()
        .filter(move |(index, _)| index % COMMAND_SHARDS == shard)
        .map(|(_, command)| command)
}

macro_rules! command_home_shards {
    ($($test:ident => $shard:literal,)+) => {
        const SHARDS_TESTED: &[usize] = &[$($shard),+];
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                assert_commands_run_where_their_home_says(cx, $shard);
            }
        )+
    };
}

command_home_shards! {
    every_command_in_shard_0_runs_where_its_home_says => 0,
    every_command_in_shard_1_runs_where_its_home_says => 1,
    every_command_in_shard_2_runs_where_its_home_says => 2,
    every_command_in_shard_3_runs_where_its_home_says => 3,
    every_command_in_shard_4_runs_where_its_home_says => 4,
    every_command_in_shard_5_runs_where_its_home_says => 5,
    every_command_in_shard_6_runs_where_its_home_says => 6,
    every_command_in_shard_7_runs_where_its_home_says => 7,
}

#[test]
fn the_command_home_shards_cover_every_command_once() {
    assert_eq!(
        SHARDS_TESTED,
        (0..COMMAND_SHARDS).collect::<Vec<_>>().as_slice()
    );
    let swept: usize = SHARDS_TESTED
        .iter()
        .map(|&shard| commands_in_shard(shard).count())
        .sum();
    assert_eq!(swept, Command::ALL.len());
}

fn assert_commands_run_where_their_home_says(cx: &mut TestAppContext, shard: usize) {
    let mut wrong = Vec::new();
    for command in commands_in_shard(shard) {
        if matches!(
            command,
            Command::CloseWindow
                | Command::Hide
                | Command::HideOthers
                | Command::ShowAll
                | Command::Minimize
                | Command::Zoom
                | Command::ToggleFullScreen
        ) || command.refusal().is_some()
        {
            continue;
        }
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://routes.example/page");
        browser.host.take_calls();
        let id = command.id();
        run(&browser, cx, id);
        let forwarded = app_commands_sent(&browser).iter().any(|sent| sent == id);
        if forwarded != (home(command) == CommandHome::App) {
            wrong.push((id, home(command), forwarded));
        }
    }
    assert!(
        wrong.is_empty(),
        "commands whose window handling disagrees with their home: {wrong:?}"
    );
}

#[gpui::test]
fn each_platform_refuses_its_missing_commands_with_a_reason_and_no_effect(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://routes.example/page");
    for platform in crate::platform::Platform::ALL {
        cx.update(|cx| crate::platform::set(platform, cx));
        for command in Command::ALL {
            let Some(reason) = command.refusal_on(platform) else {
                continue;
            };
            let before = browser.state();
            browser.host.take_calls();
            run(&browser, cx, command.id());
            let after = browser.state();
            let toasts = |state: &ardia_state::BrowserState| {
                state
                    .window(browser.window.as_str())
                    .map(|w| w.chrome.toasts.clone())
                    .unwrap_or_default()
            };
            assert_eq!(
                toasts(&after).back().map(|toast| toast.message.clone()),
                Some(crate::i18n::t(reason).to_owned()),
                "{platform:?} {}",
                command.id()
            );
            assert_eq!(app_commands_sent(&browser), Vec::<String>::new());
            assert_eq!(after.settings, before.settings, "{platform:?} {command:?}");
            assert_eq!(after.tabs, before.tabs, "{platform:?} {command:?}");
        }
    }
}

#[gpui::test]
fn app_commands_from_the_keyboard_reach_the_app(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://routes.example/page");
    browser.host.take_calls();
    for id in [
        "caretBrowsing",
        "emailPageLocation",
        "taskManager",
        "releaseNotes",
        "copyDiagnostics",
        "std:miniaturizeAll:",
        "std:arrangeWindowsInFront:",
    ] {
        run(&browser, cx, id);
        assert_eq!(app_commands_sent(&browser), vec![id.to_owned()], "{id}");
    }
}

#[gpui::test]
fn the_console_and_inspect_shortcuts_open_their_devtools_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    browser.host.take_calls();
    for (id, panel) in [
        ("javaScriptConsole", Some(DevToolsPanel::Console)),
        ("inspectElements", Some(DevToolsPanel::Inspect)),
        ("toggleDevTools", None),
    ] {
        run(&browser, cx, id);
        let calls = browser.host.take_calls();
        let expected = match panel {
            Some(panel) => HostCall::DevToolsPanel(tab.clone(), panel),
            None => HostCall::DevTools(tab.clone()),
        };
        assert!(calls.contains(&expected), "{id}: {calls:?}");
    }
}

#[gpui::test]
fn jump_to_selection_asks_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    browser.host.take_calls();
    run(&browser, cx, "jumpToSelection");
    assert!(
        browser
            .host
            .take_calls()
            .contains(&HostCall::JumpToSelection(tab))
    );
}

#[gpui::test]
fn move_to_profile_from_the_menu_moves_the_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    browser.create_profile(cx, "Work", None);
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| {
            browser
                .state()
                .profile(p.as_str())
                .is_some_and(|p| p.name == "Work")
        })
        .cloned()
        .expect("a work profile");
    browser.set_popover(
        cx,
        Some(ardia_state::windows::Popover::Custom(format!(
            "command:moveTabToProfile:{work}"
        ))),
    );
    let moved = browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.profile_id.clone());
    assert_eq!(moved, Some(work));
}

#[gpui::test]
fn move_to_window_runs_in_the_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    run(&browser, cx, "moveTabToWindow:new");
    let home_window = browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.window_id.clone());
    assert!(home_window.is_some_and(|w| w != browser.window));
}

fn selected_pair(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId, TabId) {
    let tile = browser.new_tab(cx, "https://tile.example/");
    browser.set_pin(cx, &tile, Some(TabPin::TILE));
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    browser.select_tabs(cx, vec![tile.clone(), a.clone(), b.clone()]);
    (tile, a, b)
}

#[gpui::test]
fn a_new_group_with_tabs_leaves_tiles_out_and_starts_renaming(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (tile, a, b) = selected_pair(&browser, cx);
    run(&browser, cx, "newGroupWithTabs");
    let state = browser.state();
    let group = state.group_of(a.as_str()).cloned().expect("a is grouped");
    assert_eq!(group.name, "", "the old app's groups start unnamed");
    assert!(group.tab_ids.contains(&b));
    assert!(!group.tab_ids.contains(&tile));
    assert_eq!(
        state.tab(tile.as_str()).and_then(|t| t.pin.clone()),
        Some(TabPin::TILE)
    );
    assert!(
        state
            .window(browser.window.as_str())
            .is_some_and(|w| w.chrome.selection.is_empty())
    );
    let renaming = browser.view(cx, |view| view.ui.rename.clone());
    assert_eq!(renaming, Some(RenameTarget::Group(group.id.clone())));
}

#[gpui::test]
fn a_new_group_with_tabs_in_the_top_strip_skips_the_inline_rename(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: None,
            layout: TabLayout::Top,
        },
    );
    let (_, a, _) = selected_pair(&browser, cx);
    run(&browser, cx, "newGroupWithTabs");
    assert!(browser.state().group_of(a.as_str()).is_some());
    assert_eq!(browser.view(cx, |view| view.ui.rename.clone()), None);
}

#[gpui::test]
fn new_tab_in_group_opens_the_new_tab_bar_aimed_at_the_group(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    browser.group_tabs(cx, vec![a.clone()], "Reading", false);
    let group = browser
        .state()
        .group_of(a.as_str())
        .map(|g| g.id.clone())
        .expect("a group");
    settings(
        &browser,
        cx,
        SettingsPatch::new().set("newTabOpens", "commandBar"),
    );
    let tabs = browser.tab_count();
    run(&browser, cx, "newTabInGroup");
    assert_eq!(browser.tab_count(), tabs, "the bar opens before any tab");
    let bar = browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.chrome.command_bar.clone())
        .expect("a window");
    assert!(bar.open);
    assert_eq!(bar.new_tab, Some(NewTabTarget::Group(group)));
    run(&browser, cx, "newTabInGroup");
    let open = browser
        .state()
        .window(browser.window.as_str())
        .is_some_and(|w| w.chrome.command_bar.open);
    assert!(!open, "the shortcut toggles the bar closed again");
}
