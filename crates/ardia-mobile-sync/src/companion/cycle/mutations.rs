use super::{APP, forget_old_sends, profile_scope};
use crate::companion::legacy::from_legacy_url;
use crate::companion::state::{
    Ack, BookmarkOp, BookmarkOpKind, Companion, CompanionError, CompanionState, Num, PendingSend,
    Saved,
};
use crate::companion::view::{data_owner, live_profiles, visible};
use crate::host::Host;
use crate::js;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Mutation {
    pub saved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing: Option<bool>,
}

impl Mutation {
    pub const REFUSED: Mutation = Mutation {
        saved: false,
        refused: Some(true),
        existing: None,
    };

    pub fn saved(saved: bool) -> Mutation {
        Mutation {
            saved,
            refused: None,
            existing: None,
        }
    }
}

impl Companion {
    fn is_live(&self, profile: &str) -> bool {
        self.state()
            .is_some_and(|c| live_profiles(c.scopes.get(APP)).contains_key(profile))
    }

    fn scope_for(&self, profile: &str) -> String {
        profile_scope(&data_owner(
            self.state().and_then(|c| c.scopes.get(APP)),
            profile,
        ))
    }

    pub fn send(&mut self, input: &SendInput, host: &dyn Host) -> Result<Mutation, CompanionError> {
        if !self.is_live(&input.profile) {
            self.state_mut()?;
            return Ok(Mutation::REFUSED);
        }
        let c = self.state_mut()?;
        let key = format!("send:{}", input.key);
        forget_old_sends(c, input.at);
        let known = c.sent.contains_key(&key)
            || c.published_sends.contains_key(&key)
            || c.sends.iter().any(|s| s.key == key);
        c.sent.entry(key.clone()).or_insert(Num(input.at));
        if !known {
            let value = json!({ "u": input.u, "t": input.t, "to": input.to, "from": c.device, "at": js::number(input.at) });
            c.sends.push(PendingSend {
                scope: profile_scope(&input.profile),
                key,
                value,
            });
        }
        Ok(Mutation::saved(self.save(true, host)))
    }

    pub fn removals_done(
        &mut self,
        items: &[RemovalsDone],
        host: &dyn Host,
    ) -> Result<Saved, CompanionError> {
        let c = self.state_mut()?;
        for item in items {
            let done: HashSet<&String> = item.urls.iter().collect();
            let left: Vec<String> = c
                .removals
                .get(&item.profile)
                .into_iter()
                .flatten()
                .filter(|u| !done.contains(u))
                .cloned()
                .collect();
            if left.is_empty() {
                c.removals.shift_remove(&item.profile);
            } else {
                c.removals.insert(item.profile.clone(), left);
            }
        }
        Ok(Saved {
            saved: self.save(true, host),
        })
    }

    pub fn acknowledge(
        &mut self,
        items: &[ProfileKey],
        host: &dyn Host,
    ) -> Result<Saved, CompanionError> {
        let c = self.state_mut()?;
        for item in items {
            let scope = profile_scope(&item.profile);
            if !c.acks.iter().any(|a| a.scope == scope && a.key == item.key) {
                c.acks.push(Ack {
                    scope,
                    key: item.key.clone(),
                });
            }
        }
        Ok(Saved {
            saved: self.save(true, host),
        })
    }

    pub fn add_bookmark(
        &mut self,
        input: &BookmarkInput,
        host: &dyn Host,
    ) -> Result<Mutation, CompanionError> {
        if !self.is_live(&input.profile) {
            self.state_mut()?;
            return Ok(Mutation::REFUSED);
        }
        let scope = self.scope_for(&input.profile);
        let c = self.state_mut()?;
        if has_bookmark_for(c, &scope, &input.u) {
            return Ok(Mutation {
                saved: true,
                refused: None,
                existing: Some(true),
            });
        }
        if !c
            .bookmarks
            .iter()
            .any(|o| o.scope == scope && o.key == input.key)
        {
            let value = json!({ "k": "u", "p": "other", "t": input.t, "u": input.u, "a": js::number(input.at) });
            c.bookmarks.push(BookmarkOp {
                scope,
                op: BookmarkOpKind::Add,
                key: input.key.clone(),
                value: Some(value),
            });
        }
        Ok(Mutation {
            saved: self.save(true, host),
            refused: None,
            existing: Some(false),
        })
    }

    pub fn remove_bookmark(
        &mut self,
        input: &ProfileKey,
        host: &dyn Host,
    ) -> Result<Mutation, CompanionError> {
        if !self.is_live(&input.profile) {
            self.state_mut()?;
            return Ok(Mutation::REFUSED);
        }
        let scope = self.scope_for(&input.profile);
        let c = self.state_mut()?;
        c.bookmarks
            .retain(|o| !(o.scope == scope && o.key == input.key));
        c.bookmarks.push(BookmarkOp {
            scope,
            op: BookmarkOpKind::Remove,
            key: input.key.clone(),
            value: None,
        });
        Ok(Mutation::saved(self.save(true, host)))
    }
}

fn has_bookmark_for(c: &CompanionState, scope: &str, url: &str) -> bool {
    let removing: HashSet<String> = c
        .bookmarks
        .iter()
        .filter(|o| o.scope == scope && o.op == BookmarkOpKind::Remove)
        .map(|o| format!("bm:{}", o.key))
        .collect();
    if c.bookmarks.iter().any(|o| {
        o.scope == scope
            && o.op == BookmarkOpKind::Add
            && o.value.as_ref().and_then(|v| js::as_str(js::field(v, "u"))) == Some(url)
    }) {
        return true;
    }
    let Some(state) = c.scopes.get(scope) else {
        return false;
    };
    visible(state, "bm:").any(|(key, b)| {
        !removing.contains(key)
            && js::as_str(js::field(b, "k")) == Some("u")
            && js::as_str(js::field(b, "u")).is_some_and(|u| from_legacy_url(u) == url)
    })
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SendInput {
    pub profile: String,
    pub key: String,
    pub u: String,
    pub t: String,
    pub to: String,
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProfileKey {
    pub profile: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RemovalsDone {
    pub profile: String,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BookmarkInput {
    pub profile: String,
    pub key: String,
    pub u: String,
    pub t: String,
    pub at: f64,
}
