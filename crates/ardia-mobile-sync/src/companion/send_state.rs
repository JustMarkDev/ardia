use super::state::{Companion, CompanionError};
use super::view::live_profiles;
use ardia_sync_merge::{ScopeState, pull_settled};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendState {
    Published,
    Queued,
    PendingRecovery,
    Missing,
    MissingSpace,
    Oversized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SendPublished {
    pub published: bool,
    pub state: SendState,
}

fn publication(state: &ScopeState, key: &str) -> Option<SendState> {
    if state
        .journal
        .iter()
        .flatten()
        .any(|file| file.ops.iter().any(|op| op.k == key))
    {
        return Some(SendState::PendingRecovery);
    }
    let record = state.records.get(key)?;
    (!state.outbox.iter().any(|op| op.k == key)
        && state.skipped_oversized.get(key) != Some(&record.h))
    .then_some(SendState::Published)
}

impl Companion {
    pub fn send_published(
        &self,
        key: &str,
        profile: Option<&str>,
    ) -> Result<SendPublished, CompanionError> {
        let c = self.state().ok_or(CompanionError::NotLoaded)?;
        let key = format!("send:{key}");
        let answer = |state| {
            Ok(SendPublished {
                published: state == SendState::Published,
                state,
            })
        };
        if c.published_sends.contains_key(&key) {
            return answer(SendState::Published);
        }
        let app = c.scopes.get("app");
        if let Some(queued) = c.sends.iter().find(|s| s.key == key) {
            let state = c.scopes.get(&queued.scope);
            if let Some(status) = state.and_then(|s| publication(s, &key)) {
                return answer(status);
            }
            if let Some(state) = state
                && let Some(record) = state.records.get(&key)
                && state.skipped_oversized.get(&key) == Some(&record.h)
            {
                return answer(SendState::Oversized);
            }
            if let Some(profile) = queued.scope.strip_prefix("p:").filter(|id| !id.is_empty())
                && c.pulled.get("app").copied().unwrap_or(false)
                && app.is_some_and(pull_settled)
                && !live_profiles(app).contains_key(profile)
            {
                return answer(SendState::MissingSpace);
            }
            return answer(SendState::Queued);
        }
        let mut pending = false;
        for scope in c.scopes.values() {
            if let Some(status) = publication(scope, &key) {
                if status == SendState::Published {
                    return answer(status);
                }
                pending = true;
            }
        }
        if pending {
            return answer(SendState::PendingRecovery);
        }
        if c.scopes
            .values()
            .any(|scope| scope.records.contains_key(&key))
        {
            return answer(SendState::Queued);
        }
        let settled = |scope: &str| {
            c.pulled.get(scope).copied().unwrap_or(false)
                && c.scopes
                    .get(scope)
                    .is_some_and(|state| state.joined && pull_settled(state))
        };
        let profiles = live_profiles(app);
        let destination = profile.filter(|id| !id.is_empty() && profiles.contains_key(*id));
        let mut checked = profiles
            .keys()
            .map(String::as_str)
            .filter(|id| destination.is_none_or(|destination| destination == *id));
        if settled("app") && checked.all(|id| settled(&format!("p:{id}"))) {
            answer(SendState::Missing)
        } else {
            answer(SendState::PendingRecovery)
        }
    }

    pub fn send_submitted(&self, key: &str) -> Result<bool, CompanionError> {
        let c = self.state().ok_or(CompanionError::NotLoaded)?;
        let key = format!("send:{key}");
        Ok(c.sent.contains_key(&key)
            || c.published_sends.contains_key(&key)
            || c.sends.iter().any(|s| s.key == key))
    }
}
