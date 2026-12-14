use crate::js;
use ardia_sync_merge::ScopeState;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

pub use ardia_sync_protocol::logins::{LONGEST_SEALED, fillable_origin, is_seal};
pub const LONGEST_USERNAME: usize = 512;
pub const LONGEST_OWNER_ESCAPED_BYTES: usize = 128;
pub const MOST_LOGINS: usize = 5000;
pub const MOST_LOGIN_BYTES: usize = 4 * 1024 * 1024;
pub const MOST_PENDING_LOGINS: usize = 64;
pub const LOGIN_SAVE_LIFETIME_MS: i64 = 10 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewLogin {
    pub origin: String,
    pub username: String,
    pub sealed: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewLoginOwner {
    pub owner: String,
    pub logins: Vec<ViewLogin>,
}

pub fn escaped_bytes(text: &str) -> usize {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut bytes = 0usize;
    let mut i = 0usize;
    while let Some(&unit) = units.get(i) {
        let next_low = units.get(i + 1).is_some_and(|n| n & 0xfc00 == 0xdc00);
        bytes += match unit {
            0x22 | 0x5c | 0x2f => 2,
            0x2028 | 0x2029 => 6,
            u if u < 0x20 => 6,
            u if u < 0x80 => 1,
            u if u < 0x800 => 2,
            0xd800..=0xdbff if next_low => {
                i += 1;
                4
            }
            0xd800..=0xdfff => 6,
            _ => 3,
        };
        i += 1;
    }
    bytes
}

fn owner_logins(scope: Option<&ScopeState>) -> Vec<ViewLogin> {
    let mut sealed = Vec::new();
    let Some(scope) = scope else { return sealed };
    for (key, record) in &scope.records {
        if !key.starts_with("pws:") || record.v.is_null() {
            continue;
        }
        let (Some(o), Some(u), Some(s)) = (
            js::as_str(js::field(&record.v, "o")),
            js::as_str(js::field(&record.v, "u")),
            js::as_str(js::field(&record.v, "s")),
        ) else {
            continue;
        };
        if !is_seal(s)
            || *key != ardia_sync_protocol::logins::login_key(o, u)
            || !fillable_origin(o)
            || escaped_bytes(u) > LONGEST_USERNAME
        {
            continue;
        }
        sealed.push(ViewLogin {
            origin: o.to_owned(),
            username: u.to_owned(),
            sealed: s.to_owned(),
        });
    }
    sealed.sort_by(|a, z| {
        js::order(&a.origin, &z.origin).then_with(|| js::order(&a.username, &z.username))
    });
    sealed
}

pub fn view_logins(
    owners: &[String],
    scopes: &IndexMap<String, ScopeState>,
) -> (Vec<ViewLoginOwner>, bool) {
    let mut count = 0usize;
    let mut bytes = 0usize;
    let mut truncated = false;
    let mut unique: Vec<&String> = Vec::new();
    for owner in owners {
        if !unique.contains(&owner) {
            unique.push(owner);
        }
    }
    unique.sort_by(|a, z| js::order(a, z));
    let listed = unique
        .into_iter()
        .map(|owner| {
            let mut logins = Vec::new();
            if escaped_bytes(owner) > LONGEST_OWNER_ESCAPED_BYTES {
                return ViewLoginOwner {
                    owner: owner.clone(),
                    logins,
                };
            }
            for login in owner_logins(scopes.get(&format!("p:{owner}"))) {
                let charge = escaped_bytes(&login.origin)
                    + escaped_bytes(&login.username)
                    + escaped_bytes(&login.sealed);
                if count >= MOST_LOGINS || bytes + charge > MOST_LOGIN_BYTES {
                    truncated = true;
                    continue;
                }
                count += 1;
                bytes += charge;
                logins.push(login);
            }
            ViewLoginOwner {
                owner: owner.clone(),
                logins,
            }
        })
        .collect();
    (listed, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_are_padded_base64_of_bounded_length() {
        assert!(is_seal("c3RhbGU="));
        assert!(!is_seal("c3RhbGU"));
        assert!(!is_seal("===="));
        assert!(!is_seal("ab=c"));
        assert!(!is_seal(&"a".repeat(LONGEST_SEALED + 4)));
    }
}
