use std::collections::HashMap;

use futures::FutureExt as _;
use futures::future::LocalBoxFuture;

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
