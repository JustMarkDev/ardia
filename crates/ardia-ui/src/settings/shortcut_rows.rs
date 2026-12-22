use ardia_state::BrowserState;
use ardia_state::commands::{COMMANDS, Command};
use ardia_state::shortcuts::Platform;
use gpui::SharedString;

use crate::settings::panes::{menu_position, profile_shortcut_rows};

const EXPANDED: [Command; 2] = [Command::TabSwitcher, Command::SelectTab];

const LISTED_BESIDE: [(Command, Command); 1] =
    [(Command::SearchWithLittleArdia, Command::NewLittleArdia)];

pub(crate) fn menu_anchor(id: &str) -> &str {
    LISTED_BESIDE
        .iter()
        .find(|(command, _)| command.id() == id)
        .map_or(id, |(_, beside)| beside.id())
}

pub(super) fn listed_per_variant(id: &str) -> bool {
    EXPANDED.iter().any(|command| command.id() == id)
}

pub(crate) fn has_default(state: &BrowserState, id: &str) -> Option<bool> {
    let (command, arg) =
        Command::parse_id(id).filter(|(command, _)| command.refusal().is_none())?;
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

pub(super) fn command_rows(
    platform: Platform,
) -> impl Iterator<Item = ((usize, usize), SharedString, SharedString)> {
    COMMANDS
        .iter()
        .filter(move |spec| spec.offered_on(platform))
        .filter(|spec| !listed_per_variant(spec.command.id()))
        .map(|spec| {
            let id = spec.command.id();
            let after_anchor = if menu_anchor(id) == id { 1 } else { 2 };
            (
                (menu_position(menu_anchor(id)), after_anchor),
                SharedString::new_static(id),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_list_every_command_a_platform_runs_and_none_it_refuses() {
        for platform in Platform::ALL {
            let rows: Vec<SharedString> = command_rows(platform).map(|(_, id, _)| id).collect();
            for command in Command::ALL {
                assert_eq!(
                    rows.iter().any(|id| id.as_ref() == command.id()),
                    command.refusal_on(platform).is_none() && !listed_per_variant(command.id()),
                    "{platform:?} {command:?}"
                );
            }
        }
    }
}
