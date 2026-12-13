use super::commands::run_action;
use crate::chrome_slots;
use crate::window::page_overlays::HistoryDirection;
use crate::window::swipe_overlay::{SwipeCommit, SwipeEffects};
use ardia_state::commands::Command;
use gpui::{App, Global};

pub const GESTURES: &[&str] = &[
    "swipe.back",
    "swipe.forward",
    "swipe.history",
    "drop.tab",
    "drop.group",
    "drop.split",
    "drop.pin",
    "drop.folder",
];

pub fn supported(event: &str) -> bool {
    GESTURES.contains(&event)
        || Command::parse_id(event).is_some_and(|(command, arg)| {
            arg.is_none()
                && crate::settings::SettingsDestination::from_command(command, None, None).is_none()
                && !matches!(command, Command::PluginInspector | Command::Quit)
        })
}

#[derive(Clone)]
pub struct Hook {
    pub owner: String,
    pub event: String,
    pub command: String,
    pub replace: bool,
}

#[derive(Default)]
struct Hooks(Vec<Hook>);
impl Global for Hooks {}

pub fn active(cx: &App) -> bool {
    cx.try_global::<Hooks>()
        .is_some_and(|hooks| !hooks.0.is_empty())
        && !chrome_slots::is_latched(cx)
}

pub fn set(
    owner: &str,
    event: &str,
    binding: Option<(String, bool)>,
    cx: &mut App,
) -> Result<bool, String> {
    if !supported(event) {
        return Err("Unknown or reserved action".into());
    }
    let hooks = &mut cx.default_global::<Hooks>().0;
    let old = hooks.len();
    hooks.retain(|hook| hook.owner != owner || hook.event != event);
    if let Some((command, replace)) = binding {
        if hooks.len() >= 1024 {
            return Err("Action hook limit reached".into());
        }
        hooks.push(Hook {
            owner: owner.into(),
            event: event.into(),
            command,
            replace,
        });
        cx.refresh_windows();
        Ok(true)
    } else {
        let changed = old != hooks.len();
        if changed {
            cx.refresh_windows();
        }
        Ok(changed)
    }
}

pub fn release(owner: &str, cx: &mut App) {
    let hooks = &mut cx.default_global::<Hooks>().0;
    let old = hooks.len();
    hooks.retain(|hook| hook.owner != owner);
    if old != hooks.len() {
        cx.refresh_windows();
    }
}

pub fn dispatch(event: &str, window: &str, cx: &mut App) -> bool {
    let Some(hooks) = cx.try_global::<Hooks>() else {
        return false;
    };
    if hooks.0.is_empty() || chrome_slots::is_latched(cx) {
        return false;
    }
    let matching = hooks
        .0
        .iter()
        .filter(|hook| hook.event == event)
        .cloned()
        .collect::<Vec<_>>();
    let private = chrome_slots::private_window(window);
    for hook in matching.iter().filter(|hook| !hook.replace) {
        run_action(&format!("{}/{}", hook.owner, hook.command), private, cx);
    }
    matching
        .iter()
        .rev()
        .filter(|hook| hook.replace)
        .any(|hook| run_action(&format!("{}/{}", hook.owner, hook.command), private, cx))
}

pub fn swipe(mut effects: SwipeEffects, window: &str, cx: &mut App) -> SwipeEffects {
    if let Some((_, commit)) = &effects.commit {
        let event = match commit {
            SwipeCommit::Step(HistoryDirection::Back) => "swipe.back",
            SwipeCommit::Step(HistoryDirection::Forward) => "swipe.forward",
            SwipeCommit::Offset(_) => "swipe.history",
        };
        if dispatch(event, window, cx) {
            effects.commit = None;
        }
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::commands::PluginCommandRegistry;
    use std::{cell::Cell, rc::Rc};

    #[gpui::test]
    fn only_live_allowed_replacements_consume_actions(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let owner = "plugin:test";
            let event = "swipe.back";
            let count = Rc::new(Cell::new(0));
            let calls = count.clone();
            crate::keybindings::plugins::set_command_sink(
                Some(Rc::new(move |who, id, _| {
                    assert_eq!((who, id), ("plugin:test", "handle"));
                    calls.set(calls.get() + 1);
                    true
                })),
                cx,
            );
            for command in [
                Command::Quit,
                Command::ManagePlugins,
                Command::ManageExtensions,
                Command::KeyboardShortcuts,
                Command::Autofill,
                Command::OpenSettings,
                Command::PluginInspector,
            ] {
                assert!(set(owner, command.id(), Some(("handle".into(), true)), cx).is_err());
            }
            set(owner, event, Some(("handle".into(), true)), cx).unwrap();
            assert!(!dispatch(event, "main", cx));
            cx.default_global::<PluginCommandRegistry>()
                .set_owner(owner, vec![("handle".into(), "Test".into())]);
            assert!(dispatch(event, "main", cx));
            assert!(chrome_slots::recover(cx));
            assert!(!dispatch(event, "main", cx));
            assert!(chrome_slots::exit_safe_mode(cx));
            chrome_slots::note_private_window("private", true);
            assert!(!dispatch(event, "private", cx));
            chrome_slots::note_private_window("private", false);
            set(owner, event, Some(("handle".into(), false)), cx).unwrap();
            assert!(!dispatch(event, "main", cx));
            release(owner, cx);
            assert!(!dispatch(event, "main", cx));
            assert_eq!(count.get(), 2);
        });
    }
}
