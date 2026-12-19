use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use ardia_engine::ExtensionActionStates;
use ardia_state::TabId;
use ardia_ui::host_data::ExtensionItem;
use serde_json::Value;

use super::{AppCoordinator, flag, image_of, merge_actions, parse_list, text};

pub(super) fn rows(reply: &Value) -> &[Value] {
    reply
        .get("extensions")
        .unwrap_or(reply)
        .as_array()
        .map_or(&[], Vec::as_slice)
}

pub(super) fn ids_with_flag(reply: &Value, key: &str) -> HashSet<String> {
    rows(reply)
        .iter()
        .filter(|row| flag(row, key))
        .map(|row| text(row, "id"))
        .filter(|id| !id.is_empty())
        .collect()
}

pub(super) async fn parse(
    executor: Option<&gpui::BackgroundExecutor>,
    value: &Value,
) -> Vec<ExtensionItem> {
    if rows(value).iter().any(|row| {
        ["actionIcon", "icon"].iter().any(|key| {
            row.get(*key)
                .and_then(Value::as_str)
                .is_some_and(|uri| uri.starts_with("data:"))
        })
    }) {
        let reply = value.clone();
        if let Ok(items) =
            crate::counted::prepare_in_background(executor, "ardia-extension-list", move || {
                parse_list(&reply, false)
            })
            .await
        {
            return items;
        }
    }
    super::parse_rows(value, false, |_| None)
}

#[derive(Default)]
pub(crate) struct TabActions {
    states: ExtensionActionStates,
    icons: OnceLock<HashMap<String, Arc<gpui::Image>>>,
}

impl TabActions {
    fn publish(
        self: &Arc<Self>,
        current: Option<&Arc<Self>>,
        images: HashMap<String, Arc<gpui::Image>>,
    ) -> bool {
        current.is_some_and(|active| Arc::ptr_eq(active, self)) && self.icons.set(images).is_ok()
    }

    pub(super) fn merge(&self, items: &[ExtensionItem]) -> Vec<ExtensionItem> {
        merge_actions(items, &self.states, |id, _| {
            self.icons.get()?.get(id).cloned()
        })
    }
}

impl AppCoordinator {
    pub(super) fn tab_action_states(
        &self,
        tab: &TabId,
        items: &[ExtensionItem],
    ) -> Arc<TabActions> {
        if let Some(known) = self.bridge.lock().runtime(tab).action_states.as_ref() {
            return known.clone();
        }
        let ids: Vec<String> = items
            .iter()
            .filter(|item| item.enabled && item.has_action)
            .map(|item| item.id.clone())
            .collect();
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return Arc::default();
        };
        if ids.is_empty() {
            return Arc::default();
        }
        ardia_telemetry::counts::count("extension_action_state_requests");
        let states = engine
            .extension_action_states(engine_tab, &ids)
            .unwrap_or_else(|problem| {
                ardia_telemetry::counts::count("extension_action_state_failures");
                log::debug!("{tab} has no extension action states: {problem}");
                ExtensionActionStates::new()
            });
        let actions = Arc::new(TabActions {
            states,
            icons: OnceLock::new(),
        });
        self.bridge.lock().runtime_mut(tab).action_states = Some(actions.clone());
        self.prepare_action_icons(tab, &actions);
        actions
    }

    fn prepare_action_icons(&self, tab: &TabId, actions: &Arc<TabActions>) {
        if !actions
            .states
            .values()
            .any(|s| s.icon.as_deref().is_some_and(|s| s.starts_with("data:")))
        {
            return;
        }
        let pending = Arc::downgrade(actions);
        let icons = crate::counted::prepare_in_background(
            self.background_executor.get(),
            "ardia-action-icons",
            move || {
                let actions = pending.upgrade()?;
                let images = actions
                    .states
                    .iter()
                    .filter_map(|(id, state)| Some((id.clone(), image_of(state.icon.as_deref()?)?)))
                    .collect();
                Some((actions, images))
            },
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let Ok(Some((actions, images))) = icons.await else {
                return;
            };
            let Some(me) = me.upgrade() else { return };
            let changed = actions.publish(
                me.bridge.lock().runtime(&tab).action_states.as_ref(),
                images,
            );
            if changed {
                me.refresh_snapshots();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use serde_json::json;

    const DOT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    #[test]
    fn list_icons_are_prepared_off_thread_with_the_manifest_fallback() {
        let worker = crate::counted::prepare_in_background(None, "test-extension-icons", || {
            std::thread::current().id()
        });
        assert_ne!(block_on(worker).unwrap(), std::thread::current().id());
        let rows = json!([
            {"id":"a","icon":DOT,"actionIcon":"data:invalid","incognito":true},
            {"id":"b","actionIcon":DOT,"enabled":true},
            {"enabled":true}
        ]);
        for value in [&rows, &json!({"extensions":rows})] {
            let parsed = block_on(parse(None, value));
            assert_eq!(parsed.len(), 2);
            assert!(parsed.iter().all(|item| item.icon.is_some()));
            assert_eq!(
                ids_with_flag(value, "incognito"),
                HashSet::from(["a".into()])
            );
            assert_eq!(ids_with_flag(value, "enabled"), HashSet::from(["b".into()]));
        }
    }

    #[test]
    fn only_the_current_tab_snapshot_can_publish_its_action_icons_once() {
        let item = ExtensionItem {
            id: "a".into(),
            ..Default::default()
        };
        let items = [item];
        let mut state = TabActions::default();
        state.states.entry("a".into()).or_default().icon = Some(DOT.into());
        let current = Arc::new(state);
        let other = Arc::new(TabActions::default());
        let images = HashMap::from([("a".to_owned(), image_of(DOT).unwrap())]);
        assert!(!current.publish(None, images.clone()));
        assert!(!current.publish(Some(&other), images.clone()));
        assert!(current.merge(&items)[0].icon.is_none());
        assert!(current.publish(Some(&current), images));
        assert!(!current.publish(Some(&current), HashMap::new()));
        assert!(current.merge(&items)[0].icon.is_some());
        assert!(other.merge(&items)[0].icon.is_none());
    }
}
