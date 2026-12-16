use ardia_state::actions::{Action, NewTab};
use ardia_state::{ContainerId, TabId};

use super::{Done, Runner, Space, err};

impl Runner<'_> {
    pub(super) fn open_tabs(
        &self,
        urls: &[String],
        to: &Space,
        container: Option<&ContainerId>,
        created: &mut Vec<TabId>,
    ) -> Done<Vec<TabId>> {
        let mut ids = Vec::new();
        for url in urls {
            let made = self
                .act(Action::NewTab {
                    window: to.window.clone(),
                    tab: NewTab {
                        url: Some(url.clone()).filter(|u| !u.is_empty()),
                        profile: Some(to.profile.clone()),
                        background: true,
                        after: ids.last().cloned(),
                        container: container.cloned(),
                        ..NewTab::default()
                    },
                })
                .and_then(|o| o.tab);
            let Some(id) = made else {
                let shown = if url.is_empty() {
                    "A New Tab"
                } else {
                    url.as_str()
                };
                return Err(err(
                    "refused",
                    format!(
                        "{shown} didn't open: a tab.opening rule cancelled it, or Ardia refused it."
                    ),
                ));
            };
            ids.push(id.clone());
            created.push(id);
        }
        Ok(ids)
    }
}
