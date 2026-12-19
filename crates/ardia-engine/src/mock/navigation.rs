use std::collections::BTreeSet;

use super::{MockBrowserEngine, MockState, origin_of, title_for};
use crate::commands::ProfileCommand;
use crate::error::EngineResult;
use crate::events::EngineEvent;
use crate::types::{EngineProfileId, EngineTabId, NavigationEntry};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockRequest {
    pub profile: EngineProfileId,
    pub url: String,
    pub held: bool,
}

#[derive(Default)]
pub(super) struct MockNavigations {
    holds: BTreeSet<EngineProfileId>,
    requests: Vec<MockRequest>,
}

impl MockState {
    pub(super) fn note_request(&mut self, profile: EngineProfileId, url: &str) {
        if url.is_empty() {
            return;
        }
        let held = self.navigations.holds.contains(&profile);
        self.navigations.requests.push(MockRequest {
            profile,
            url: url.to_owned(),
            held,
        });
    }

    pub(super) fn note_tab_request(&mut self, tab: EngineTabId, url: &str) {
        if let Some(profile) = self.tabs.get(&tab).and_then(|entry| entry.info.profile) {
            self.note_request(profile, url);
        }
    }

    pub(super) fn mark_released(&mut self, profile: EngineProfileId) {
        if let Some(entry) = self.profiles.get_mut(&profile) {
            entry.released = true;
        }
        self.note_hold(profile, &ProfileCommand::Release);
    }

    pub(super) fn note_hold(&mut self, profile: EngineProfileId, command: &ProfileCommand) {
        match command {
            ProfileCommand::HoldNavigationsUntilRulesetsOf { .. } => {
                self.navigations.holds.insert(profile);
            }
            ProfileCommand::Release
            | ProfileCommand::ReleaseNavigationHold { .. }
            | ProfileCommand::ReleaseNavigationHoldReady => {
                self.navigations.holds.remove(&profile);
            }
            _ => {}
        }
    }
}

impl MockBrowserEngine {
    pub fn requests(&self) -> Vec<MockRequest> {
        self.state.lock().navigations.requests.clone()
    }

    pub fn holds_navigations(&self, profile: EngineProfileId) -> bool {
        self.state.lock().navigations.holds.contains(&profile)
    }

    pub fn set_pending_page(&self, tab: EngineTabId, url: &str, loading: bool) -> EngineResult<()> {
        let mut state = self.state.lock();
        let entry = state.tab(tab)?;
        entry.history.clear();
        entry.index = 0;
        entry.info.url = url.to_owned();
        entry.info.loading = loading;
        entry.info.committed_url.clear();
        entry.info.committed_document_count = 0;
        Ok(())
    }

    pub fn push_same_document(&self, tab: EngineTabId, url: &str) -> EngineResult<()> {
        let (can_go_back, can_go_forward) = {
            let mut state = self.state.lock();
            let entry = state.tab(tab)?;
            let keep = if entry.history.is_empty() {
                0
            } else {
                entry.index + 1
            };
            entry.history.truncate(keep);
            for item in &mut entry.history {
                item.current = false;
            }
            entry.history.push(NavigationEntry {
                url: url.to_owned(),
                title: title_for(url),
                committed: true,
                current: true,
            });
            entry.index = entry.history.len() - 1;
            entry.info.url = url.to_owned();
            entry.info.committed_url = url.to_owned();
            let origin = origin_of(url);
            entry.info.committed_origin = origin.clone();
            entry.info.document_origin = origin;
            entry.info.can_go_back = entry.index > 0;
            entry.info.can_go_forward = entry.index + 1 < entry.history.len();
            (entry.info.can_go_back, entry.info.can_go_forward)
        };
        self.bus.publish(EngineEvent::UrlChanged {
            tab,
            url: url.to_owned(),
        });
        self.bus.publish(EngineEvent::NavigationStateChanged {
            tab,
            can_go_back,
            can_go_forward,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;

    use super::MockBrowserEngine;
    use crate::BrowserEngine;
    use crate::commands::ProfileCommand;

    fn hold() -> ProfileCommand {
        ProfileCommand::HoldNavigationsUntilRulesetsOf {
            extension_id: "blocker".into(),
        }
    }

    #[test]
    fn a_profile_reopened_after_a_release_or_an_idle_unload_starts_without_a_hold() {
        let engine = MockBrowserEngine::started();
        let profile = block_on(engine.load_profile("Profile 1")).unwrap();
        engine.profile_command(profile, hold()).unwrap();
        engine
            .profile_command(
                profile,
                ProfileCommand::SetFlag {
                    flag: crate::types::ProfileFlag::PreloadPages,
                    on: true,
                },
            )
            .unwrap();
        assert!(engine.holds_navigations(profile));
        engine
            .profile_command(profile, ProfileCommand::Release)
            .unwrap();
        let reopened = block_on(engine.load_profile("Profile 1")).unwrap();
        assert_eq!(reopened, profile);
        assert!(!engine.holds_navigations(reopened));

        engine.profile_command(reopened, hold()).unwrap();
        assert_eq!(engine.unload_idle_profile(reopened).unwrap(), "released");
        let again = block_on(engine.load_profile("Profile 1")).unwrap();
        assert!(!engine.holds_navigations(again));
    }
}
