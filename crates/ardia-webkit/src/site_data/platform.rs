use std::collections::{BTreeMap, HashMap};

use futures::FutureExt as _;
use futures::future::LocalBoxFuture;

use super::{MutationSubmitted, PageCookie, StillWanted, StorageChange, WebKitRead, WebKitWritten};

pub fn read_with_cookie_completion(
    _profile: &str,
    _domains: &[String],
    _origins: &[String],
    _completed: impl FnOnce() + 'static,
    _still: StillWanted,
    _foreground: impl Fn() -> bool + 'static,
) -> LocalBoxFuture<'static, Option<WebKitRead>> {
    futures::future::ready(None).boxed_local()
}

pub fn write_tracked(
    _profile: &str,
    _epoch: u64,
    _set: Vec<PageCookie>,
    _remove: Vec<PageCookie>,
    _storage: BTreeMap<String, StorageChange>,
    _still: Option<StillWanted>,
    _submitted: Option<MutationSubmitted>,
) -> LocalBoxFuture<'static, Option<WebKitWritten>> {
    futures::future::ready(None).boxed_local()
}

pub(super) fn cancel_queued_writes(_: &str) -> usize {
    0
}

pub struct WebKitClearSnapshot;

pub fn snapshot_webkit_site_clear(
    _profile: &str,
    _target_site: &str,
) -> LocalBoxFuture<'static, (WebKitClearSnapshot, Vec<String>, bool)> {
    futures::future::ready((WebKitClearSnapshot, Vec::new(), true)).boxed_local()
}

pub fn execute_webkit_site_clear(
    _snapshot: WebKitClearSnapshot,
    _target_site: &str,
    _resolved: &HashMap<String, String>,
) -> LocalBoxFuture<'static, (u64, bool)> {
    futures::future::ready((0, true)).boxed_local()
}
