use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{
    Base, Merged, PageCookie, WebKitReadGrants, cookie_key, cookie_reaches_host, domain_of_key,
    host_of_origin,
};
use crate::coordinator::AppCoordinator;

pub(super) struct ChromiumDeletionProof {
    pub(super) read: WebKitReadGrants,
    pub(super) observed: HashMap<String, Arc<HashMap<String, u64>>>,
}

pub(super) fn restore_base_key(before: &Base, merged: &mut Base, key: &str) {
    if let Some(value) = before.get(key) {
        merged.insert(key.to_owned(), value.clone());
    } else {
        merged.remove(key);
    }
}

pub(super) struct CookieWriteContext<'a> {
    pub(super) app: &'a AppCoordinator,
    pub(super) profile: &'a str,
    pub(super) epoch: u64,
    pub(super) proof: &'a ChromiumDeletionProof,
    pub(super) cookie_base: &'a Base,
    pub(super) present: &'a HashMap<String, &'a PageCookie>,
}

pub(super) fn filter_chromium_cookie_writes(
    ctx: CookieWriteContext<'_>,
    cookie_merge: &mut Merged<PageCookie>,
    set: &mut Vec<PageCookie>,
    remove: &mut Vec<PageCookie>,
) {
    let CookieWriteContext {
        app,
        profile,
        epoch,
        proof,
        cookie_base,
        present,
    } = ctx;
    let current = app.webkit_origins_with_checked_data(profile);
    let observed = app.observed_cookie_deletions(profile, epoch, cookie_base, &current);
    let hosts: Vec<_> = proof
        .read
        .cookies
        .iter()
        .filter(|(origin, grant)| current.get(*origin) == Some(*grant))
        .map(|(origin, _)| host_of_origin(origin))
        .collect();
    let authorized = |key: &str| {
        hosts
            .iter()
            .any(|host| cookie_reaches_host(domain_of_key(key), host))
    };
    let mut rejected = HashSet::new();
    cookie_merge.put.retain(|(key, cookie)| {
        if present
            .get(key)
            .is_some_and(|old| old.value != cookie.value)
            && !authorized(key)
        {
            restore_base_key(cookie_base, &mut cookie_merge.base, key);
            rejected.insert(key.clone());
            return false;
        }
        true
    });
    set.retain(|cookie| !rejected.contains(&cookie_key(cookie)));
    cookie_merge.drop.retain(|(key, _)| {
        let observed_authorized =
            proof
                .observed
                .get(key)
                .zip(observed.get(key))
                .is_some_and(|(captured, live)| {
                    captured.iter().any(|(origin, grant)| {
                        live.get(origin) == Some(grant)
                            && current.get(origin) == Some(grant)
                            && cookie_reaches_host(domain_of_key(key), &host_of_origin(origin))
                    })
                });
        if !authorized(key) && !observed_authorized {
            restore_base_key(cookie_base, &mut cookie_merge.base, key);
            rejected.insert(key.clone());
            return false;
        }
        true
    });
    remove.retain(|cookie| !rejected.contains(&cookie_key(cookie)));
}
