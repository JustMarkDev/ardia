use std::rc::Rc;
use std::sync::Arc;

use ardia_state::omnibox::suggest::Suggestion;
use gpui::TestAppContext;
use parking_lot::Mutex;

use super::support::Browser;
use crate::keybindings::plugins::set_command_sink;
use crate::plugins::commands::PluginCommandRegistry;

const OWNER: &str = "plugin:youtube-summary";
const COMMAND: &str = "youtube-summary.active";
const TITLE: &str = "Summarize to Obsidian";
const ACTION: &str = "plugin:youtube-summary/youtube-summary.active";

type Fired = Arc<Mutex<Vec<(String, String)>>>;

fn listen(cx: &mut TestAppContext) -> Fired {
    let fired: Fired = Arc::default();
    let seen = Arc::clone(&fired);
    cx.update(|cx| {
        set_command_sink(
            Some(Rc::new(
                move |owner: &str, command: &str, _: &mut gpui::App| {
                    seen.lock().push((owner.to_owned(), command.to_owned()));
                    true
                },
            )),
            cx,
        );
        cx.default_global::<PluginCommandRegistry>()
            .set_owner(OWNER, vec![(COMMAND.to_owned(), TITLE.to_owned())]);
    });
    fired
}

fn listed_actions(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    browser
        .handle
        .update(cx, |view, _, cx| {
            let mut ids = Vec::new();
            for index in 0..16 {
                view.panel.select(index, cx);
                if let Some(Suggestion::Action { id, .. }) = view.panel.chosen()
                    && !ids.contains(id)
                {
                    ids.push(id.clone());
                }
            }
            ids
        })
        .expect("the window is open")
}

fn select_action(browser: &Browser, cx: &mut TestAppContext, wanted: &str) {
    browser
        .handle
        .update(cx, |view, _, cx| {
            let found = (0..16).find(|index| {
                view.panel.select(*index, cx);
                matches!(view.panel.chosen(), Some(Suggestion::Action { id, .. }) if id == wanted)
            });
            assert!(found.is_some(), "{wanted} is a row in the command bar");
        })
        .expect("the window is open");
}

#[gpui::test]
fn a_plugin_command_is_a_command_bar_row_that_runs_the_plugin(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let fired = listen(cx);
    browser.keys(cx, "cmd-t");
    assert!(super::support::bar_open(&browser, cx));
    browser.typed(cx, "summarize to obsidian");
    browser.settle_rows(cx);
    assert!(
        listed_actions(&browser, cx).contains(&ACTION.to_owned()),
        "the plugin's command is offered"
    );
    select_action(&browser, cx, ACTION);
    browser.keys(cx, "enter");
    assert_eq!(
        *fired.lock(),
        vec![(OWNER.to_owned(), COMMAND.to_owned())],
        "choosing the row runs the plugin's command"
    );
}

#[gpui::test]
fn a_released_plugin_leaves_no_command_bar_row(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let fired = listen(cx);
    cx.update(|cx| {
        assert_eq!(
            cx.default_global::<PluginCommandRegistry>()
                .unregister_owner(OWNER),
            1
        );
    });
    browser.keys(cx, "cmd-t");
    browser.typed(cx, "summarize to obsidian");
    browser.settle_rows(cx);
    assert!(!listed_actions(&browser, cx).contains(&ACTION.to_owned()));
    cx.update(|cx| assert!(!crate::plugins::commands::run_action(ACTION, false, cx)));
    assert!(fired.lock().is_empty());
}

#[gpui::test]
fn a_plugin_command_row_runs_from_little_ardia_too(cx: &mut TestAppContext) {
    use crate::little_ardia::LittleArdiaWindowView;
    use crate::{OpenWindowTarget, UiHost, open_little_ardia_window};
    let host = crate::mock::MockUiHost::fresh();
    cx.update(crate::bind_global_keybindings);
    let id = host
        .open_window(
            ardia_state::windows::WindowKind::LittleArdia,
            Some("https://www.youtube.com/watch?v=1"),
        )
        .expect("a little window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| {
            open_little_ardia_window(
                shared,
                OpenWindowTarget {
                    window_id: id,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<LittleArdiaWindowView>()
        .expect("a little ardia window");
    cx.run_until_parked();
    let fired = listen(cx);
    handle
        .update(cx, |_, window, cx| {
            window.dispatch_action(
                Box::new(crate::keybindings::RunCommand {
                    id: ACTION.into(),
                    shortcut_modifiers: None,
                }),
                cx,
            )
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(*fired.lock(), vec![(OWNER.to_owned(), COMMAND.to_owned())]);
}

#[gpui::test]
fn safe_mode_hides_and_blocks_plugin_command_rows(cx: &mut TestAppContext) {
    let _browser = Browser::open(cx);
    let fired = listen(cx);
    cx.update(|cx| {
        assert_eq!(crate::plugins::commands::actions(false, cx).len(), 1);
        assert!(crate::chrome_slots::enter_safe_mode(cx));
        assert!(crate::plugins::commands::actions(false, cx).is_empty());
        assert!(!crate::plugins::commands::run_action(ACTION, false, cx));
        assert!(crate::chrome_slots::exit_safe_mode(cx));
        assert!(crate::plugins::commands::run_action(ACTION, false, cx));
    });
    assert_eq!(*fired.lock(), vec![(OWNER.to_owned(), COMMAND.to_owned())]);
}

#[gpui::test]
fn the_open_command_bar_follows_plugins_starting_and_stopping(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-t");
    browser.typed(cx, "summarize to obsidian");
    browser.settle_rows(cx);
    assert!(!listed_actions(&browser, cx).contains(&ACTION.to_owned()));
    let fired = listen(cx);
    browser.typed(cx, " ");
    browser.settle_rows(cx);
    assert!(
        listed_actions(&browser, cx).contains(&ACTION.to_owned()),
        "a plugin that starts while the bar is open shows up on the next keystroke"
    );
    cx.update(|cx| {
        cx.default_global::<PluginCommandRegistry>()
            .unregister_owner(OWNER)
    });
    browser.keys(cx, "backspace");
    browser.settle_rows(cx);
    assert!(
        !listed_actions(&browser, cx).contains(&ACTION.to_owned()),
        "a plugin that stops while the bar is open leaves it on the next keystroke"
    );
    assert!(fired.lock().is_empty());
}
