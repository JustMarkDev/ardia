use ardia_state::omnibox::suggest::CommandAction;
use gpui::{App, Global};

use crate::keybindings::plugins::PluginCommandSink;

pub const ACTION_PREFIX: &str = "plugin:";
pub const MAX_OWNER_COMMANDS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommand {
    pub owner: String,
    pub id: String,
    pub title: String,
}

impl PluginCommand {
    pub fn action_id(&self) -> String {
        format!("{}/{}", self.owner, self.id)
    }
}

#[derive(Default)]
pub struct PluginCommandRegistry {
    commands: Vec<PluginCommand>,
}

impl Global for PluginCommandRegistry {}

impl PluginCommandRegistry {
    pub fn set_owner(&mut self, owner: &str, listed: Vec<(String, String)>) -> usize {
        self.commands.retain(|command| command.owner != owner);
        let mut added = 0;
        for (id, title) in listed.into_iter().take(MAX_OWNER_COMMANDS) {
            if self
                .commands
                .iter()
                .any(|known| known.owner == owner && known.id == id)
            {
                continue;
            }
            self.commands.push(PluginCommand {
                owner: owner.to_owned(),
                id,
                title,
            });
            added += 1;
        }
        added
    }

    pub fn unregister_owner(&mut self, owner: &str) -> usize {
        let before = self.commands.len();
        self.commands.retain(|command| command.owner != owner);
        before - self.commands.len()
    }

    pub fn commands(&self) -> &[PluginCommand] {
        &self.commands
    }

    pub fn find_action(&self, action_id: &str) -> Option<&PluginCommand> {
        if !action_id.starts_with(ACTION_PREFIX) {
            return None;
        }
        self.commands
            .iter()
            .find(|command| command.action_id() == action_id)
    }
}

pub fn shown(owner: &str, private: bool, allowed: &dyn Fn(&str) -> bool) -> bool {
    !private || allowed(owner)
}

pub fn actions_in(
    registry: &PluginCommandRegistry,
    private: bool,
    allowed: &dyn Fn(&str) -> bool,
) -> Vec<CommandAction> {
    registry
        .commands()
        .iter()
        .filter(|command| shown(&command.owner, private, allowed))
        .map(|command| CommandAction {
            id: command.action_id(),
            title: command.title.clone(),
            keywords: keywords(command),
            hint: None,
            icon: None,
        })
        .collect()
}

fn keywords(command: &PluginCommand) -> Vec<String> {
    let mut words: Vec<String> = command
        .id
        .split(['.', '-', '_', ':'])
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if let Some(plugin) = command.owner.strip_prefix(ACTION_PREFIX) {
        words.push(plugin.to_lowercase());
    }
    words.dedup();
    words
}

pub fn actions(private: bool, cx: &App) -> Vec<CommandAction> {
    if crate::chrome_slots::is_latched(cx) {
        return Vec::new();
    }
    cx.try_global::<PluginCommandRegistry>()
        .map(|registry| actions_in(registry, private, &crate::chrome_slots::private_allowed))
        .unwrap_or_default()
}

pub fn is_action(id: &str) -> bool {
    id.starts_with(ACTION_PREFIX) && id.contains('/')
}

pub fn run_action(action_id: &str, private: bool, cx: &mut App) -> bool {
    if crate::chrome_slots::is_latched(cx) {
        return false;
    }
    let Some(command) = cx
        .try_global::<PluginCommandRegistry>()
        .and_then(|registry| registry.find_action(action_id))
        .filter(|command| {
            shown(
                &command.owner,
                private,
                &crate::chrome_slots::private_allowed,
            )
        })
        .cloned()
    else {
        return false;
    };
    let Some(sink) = cx
        .try_global::<PluginCommandSink>()
        .and_then(|sink| sink.0.clone())
    else {
        return false;
    };
    let accepted = sink(&command.owner, &command.id, cx);
    if accepted {
        ardia_telemetry::counts::count("plugin_commands_run_from_bar");
    }
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(id, title)| ((*id).to_owned(), (*title).to_owned()))
            .collect()
    }

    #[test]
    fn owners_replace_and_release_only_their_commands() {
        let mut registry = PluginCommandRegistry::default();
        assert_eq!(
            registry.set_owner("plugin:a", listed(&[("a.go", "Go"), ("a.go", "Again")])),
            1
        );
        registry.set_owner("plugin:b", listed(&[("shared.run", "Run B")]));
        registry.set_owner("plugin:a", listed(&[("shared.run", "Run A")]));
        let ids: Vec<String> = registry
            .commands()
            .iter()
            .map(PluginCommand::action_id)
            .collect();
        assert_eq!(
            ids,
            vec![
                "plugin:b/shared.run".to_owned(),
                "plugin:a/shared.run".to_owned()
            ]
        );
        assert_eq!(
            registry
                .find_action("plugin:a/shared.run")
                .map(|c| c.title.as_str()),
            Some("Run A")
        );
        assert!(registry.find_action("shared.run").is_none());
        assert_eq!(registry.unregister_owner("plugin:a"), 1);
        assert!(registry.find_action("plugin:a/shared.run").is_none());
        assert!(registry.find_action("plugin:b/shared.run").is_some());
    }

    #[test]
    fn an_owner_lists_at_most_the_cap() {
        let mut registry = PluginCommandRegistry::default();
        let many: Vec<(String, String)> = (0..MAX_OWNER_COMMANDS + 5)
            .map(|n| (format!("c{n}"), format!("C {n}")))
            .collect();
        assert_eq!(registry.set_owner("plugin:a", many), MAX_OWNER_COMMANDS);
    }

    #[test]
    fn private_windows_list_only_allowed_owners() {
        let mut registry = PluginCommandRegistry::default();
        registry.set_owner("plugin:a", listed(&[("a.go", "Go A")]));
        registry.set_owner("plugin:b", listed(&[("b.go", "Go B")]));
        let only_b = |owner: &str| owner == "plugin:b";
        let normal: Vec<String> = actions_in(&registry, false, &only_b)
            .into_iter()
            .map(|a| a.title)
            .collect();
        assert_eq!(normal, vec!["Go A".to_owned(), "Go B".to_owned()]);
        let private: Vec<String> = actions_in(&registry, true, &only_b)
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(private, vec!["plugin:b/b.go".to_owned()]);
        let keywords = &actions_in(&registry, false, &only_b)[0].keywords;
        assert!(keywords.contains(&"go".to_owned()));
        assert!(keywords.contains(&"a".to_owned()));
    }

    #[test]
    fn action_ids_are_recognised() {
        assert!(is_action("plugin:demo/demo.run"));
        assert!(!is_action("plugin:demo"));
        assert!(!is_action("reload"));
    }
}
