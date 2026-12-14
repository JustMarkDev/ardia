use ardia_state::BrowserState;
use ardia_state::commands::{COMMANDS, Command};
use gpui::SharedString;

use crate::settings::panes::{menu_position, profile_shortcut_rows};

const EXPANDED: [Command; 2] = [Command::TabSwitcher, Command::SelectTab];

pub(super) fn listed_per_variant(id: &str) -> bool {
    EXPANDED.iter().any(|command| command.id() == id)
}

pub(crate) fn has_default(state: &BrowserState, id: &str) -> Option<bool> {
    let (command, arg) = Command::parse_id(id)?;
    let spec = command.spec();
    if EXPANDED.contains(&command) {
        return Some(!spec.variant(arg)?.keys.is_empty());
    }
    if arg.is_some() {
        let index = crate::keybindings::profile_shortcut_index(state, id)?;
        return Some(index < ardia_state::shortcuts::PROFILE_SHORTCUTS);
    }
    Some(!spec.keys.is_empty())
}

pub(super) fn command_rows() -> impl Iterator<Item = ((usize, usize), SharedString, SharedString)> {
    COMMANDS
        .iter()
        .filter(|spec| !listed_per_variant(spec.command.id()))
        .map(|spec| {
            (
                (menu_position(spec.command.id()), 1),
                SharedString::new_static(spec.command.id()),
                SharedString::new_static(spec.title),
            )
        })
}

pub(super) fn expanded_rows(
    state: &BrowserState,
) -> impl Iterator<Item = ((usize, usize), SharedString, SharedString)> {
    let profiles_at = menu_position(Command::NextProfile.id());
    EXPANDED
        .into_iter()
        .flat_map(|command| {
            command.spec().variants.iter().map(move |variant| {
                let id = format!("{}:{}", command.id(), variant.arg);
                (
                    (menu_position(&id), 1),
                    SharedString::from(id),
                    SharedString::new_static(variant.title),
                )
            })
        })
        .chain(
            profile_shortcut_rows(state)
                .into_iter()
                .map(move |(id, title)| ((profiles_at, 0), id, title)),
        )
}
