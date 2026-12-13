use super::cycle::Mutation;
use super::logins::{
    LONGEST_USERNAME, MOST_PENDING_LOGINS, escaped_bytes, fillable_origin, is_seal,
};
use super::state::{Companion, CompanionError, LoginValue, Num, PendingLogin};
use super::view::{data_owner, live_profiles};
use crate::host::Host;
use ardia_sync_merge::Millis;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LoginInput {
    pub profile: String,
    pub owner: String,
    pub origin: String,
    pub username: String,
    pub sealed: String,
    #[serde(default)]
    pub at: Option<f64>,
}

impl Companion {
    pub fn save_login(
        &mut self,
        input: &LoginInput,
        host: &dyn Host,
        now: Millis,
    ) -> Result<Mutation, CompanionError> {
        let c = self.state_mut()?;
        let app = c.scopes.get("app");
        if !live_profiles(app).contains_key(&input.profile) {
            return Ok(Mutation::REFUSED);
        }
        if !fillable_origin(&input.origin)
            || escaped_bytes(&input.username) > LONGEST_USERNAME
            || !is_seal(&input.sealed)
        {
            return Ok(Mutation::REFUSED);
        }
        let scope = format!("p:{}", data_owner(app, &input.profile));
        if scope != format!("p:{}", input.owner) {
            return Ok(Mutation::REFUSED);
        }
        let key = format!("pws:{}\n{}", input.origin, input.username);
        let others: Vec<PendingLogin> = c
            .logins
            .iter()
            .filter(|l| l.scope != scope || l.key != key)
            .cloned()
            .collect();
        if others.len() >= MOST_PENDING_LOGINS {
            return Ok(Mutation::REFUSED);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "millisecond times are far below 2^53"
        )]
        let at = input.at.filter(|a| a.is_finite()).unwrap_or(now as f64);
        let seen = c
            .scopes
            .get(&scope)
            .and_then(|s| s.records.get(&key))
            .map(|r| r.h.clone());
        let previous = std::mem::replace(&mut c.logins, others);
        c.logins.push(PendingLogin {
            profile: input.profile.clone(),
            scope,
            key,
            value: LoginValue {
                o: input.origin.clone(),
                u: input.username.clone(),
                s: input.sealed.clone(),
            },
            seen,
            at: Num(at),
        });
        let saved = self.save(true, host);
        if !saved && let Ok(c) = self.state_mut() {
            c.logins = previous;
        }
        Ok(Mutation::saved(saved))
    }
}
