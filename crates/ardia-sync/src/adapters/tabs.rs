use std::collections::HashSet;

use ardia_state::actions::{Action, NewTab};
use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::{Adapter, ApplyRecords, ExtractContext, Extraction};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use ardia_state::windows::{Toast, ToastKind, WindowKind};
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};
use serde_json::{Map, Value, json};

use super::{CycleContext, DEVICE, DEVICE_TABS, SEND};
use crate::summary;
use crate::{Scopes, profile_scope};
use ardia_state::sync_api::{DeviceKind, device_label, device_symbol};

pub use ardia_sync_protocol::tabs::{
    MAX_DEVICE_TABS, MAX_SENT_TITLE, MAX_SENT_URL, RECEIVED_KEPT_MS,
    SEND_LIFETIME_MS as SEND_KEPT_MS, is_web_page_url, sendable_url,
};
pub const SHOW_TAB_ACTION: &str = "showSyncedTab:";

#[derive(Clone, Debug, PartialEq)]
pub struct SendRecord {
    pub u: String,
    pub t: String,
    pub to: String,
    pub from: String,
    pub at: i64,
}

impl SendRecord {
    pub fn to_value(&self) -> Value {
        json!({ "u": self.u, "t": self.t, "to": self.to, "from": self.from, "at": self.at })
    }
}

pub fn send_record(value: Option<&Value>) -> Option<SendRecord> {
    let v = value?.as_object()?;
    let to = v.get("to")?.as_str()?.to_owned();
    let from = v.get("from")?.as_str()?.to_owned();
    let u = v
        .get("u")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let t: String = v
        .get("t")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .encode_utf16()
        .take(MAX_SENT_TITLE)
        .collect::<Vec<u16>>()
        .pipe_utf16();
    let at = v
        .get("at")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map_or(0, |n| n as i64);
    Some(SendRecord { u, t, to, from, at })
}

trait PipeUtf16 {
    fn pipe_utf16(self) -> String;
}

impl PipeUtf16 for Vec<u16> {
    fn pipe_utf16(self) -> String {
        String::from_utf16_lossy(&self)
    }
}

pub struct DeviceTabsAdapter {
    cx: CycleContext,
    profile: ProfileId,
    key: String,
    retired: bool,
}

impl DeviceTabsAdapter {
    pub fn new(cx: &CycleContext, profile: &ProfileId, retired: bool) -> Self {
        DeviceTabsAdapter {
            cx: cx.clone(),
            profile: profile.clone(),
            key: format!("{DEVICE_TABS}{}", cx.device_id),
            retired,
        }
    }
}

pub fn device_tabs_value(state: &BrowserState, profile: &ProfileId, name: &str) -> Value {
    let mut open: Vec<&std::sync::Arc<ardia_state::tabs::Tab>> = state
        .tabs
        .values()
        .filter(|t| {
            t.profile_id == *profile
                && t.pin.is_none()
                && !t.page.is_asleep()
                && is_web_page_url(&t.url)
                && state
                    .windows
                    .get(&t.window_id)
                    .is_some_and(|w| w.kind != WindowKind::Incognito)
                && !t.live.peek
        })
        .collect();
    open.sort_by_key(|t| std::cmp::Reverse(t.last_active_at));
    let tabs: Vec<Value> = open
        .into_iter()
        .take(MAX_DEVICE_TABS)
        .map(|t| json!({ "u": t.url, "t": t.custom_title.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| t.title.clone()) }))
        .collect();
    json!({ "n": name, "tabs": tabs })
}

impl Adapter for DeviceTabsAdapter {
    fn prefix(&self) -> &str {
        DEVICE_TABS
    }

    fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
        let mine = self.key.clone();
        let mut values = IndexMap::new();
        if !self.retired {
            let state = self.cx.view.profile_view(&self.profile)?;
            values.insert(
                self.key.clone(),
                device_tabs_value(&state, &self.profile, &self.cx.device_name),
            );
        }
        Some(Extraction::of(values).ignoring(move |key| key != mine))
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        true
    }
}

fn ledger_of(doc: &SyncDoc, scope: &str) -> (Map<String, Value>, Map<String, Value>) {
    let ledger = doc.extra.get("sends").and_then(|s| s.get(scope));
    let outgoing = ledger
        .and_then(|l| l.get("outgoing"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let received = ledger
        .and_then(|l| l.get("received"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (outgoing, received)
}

fn store_ledger(
    doc: &mut SyncDoc,
    scope: &str,
    outgoing: Map<String, Value>,
    received: Map<String, Value>,
) {
    let mut sends = doc
        .extra
        .get("sends")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    sends.insert(
        scope.to_owned(),
        json!({ "outgoing": outgoing, "received": received }),
    );
    doc.extra.insert("sends".into(), Value::Object(sends));
}

pub fn queue_send(
    doc: &mut SyncDoc,
    scopes: &Scopes,
    state: &BrowserState,
    tab: &TabId,
    device: &str,
    now: i64,
) -> bool {
    let Some(tab) = state.tab(tab.as_str()) else {
        return false;
    };
    let Some(link) = doc.profiles.get(tab.profile_id.as_str()).cloned() else {
        return false;
    };
    let Some(me) = doc.device_id.clone() else {
        return false;
    };
    if !sendable_url(&tab.url)
        || !summary::send_targets(doc, scopes, &tab.profile_id, now)
            .iter()
            .any(|d| d.id == device)
    {
        return false;
    }
    let title = tab
        .custom_title
        .clone()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| tab.title.clone());
    let send = SendRecord {
        u: tab.url.clone(),
        t: title,
        to: device.to_owned(),
        from: me,
        at: now,
    };
    let scope = profile_scope(&link.sync_id);
    let (mut outgoing, received) = ledger_of(doc, &scope);
    outgoing.insert(
        format!("{SEND}{}", uuid::Uuid::new_v4().hyphenated()),
        send.to_value(),
    );
    store_ledger(doc, &scope, outgoing, received);
    true
}

pub fn record_open_tab_closes(doc: &mut SyncDoc, closes: &[(ProfileId, String)]) -> bool {
    let mut all = doc
        .extra
        .get("tabCloses")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    for (profile, key) in closes {
        let Some(link) = doc.profiles.get(profile.as_str()) else {
            continue;
        };
        let scope = profile_scope(&link.sync_id);
        let list = all.entry(scope).or_insert_with(|| json!([]));
        if let Some(list) = list.as_array_mut()
            && !list.iter().any(|k| k.as_str() == Some(key))
        {
            list.push(Value::String(key.clone()));
            changed = true;
        }
    }
    if changed {
        doc.extra.insert("tabCloses".into(), Value::Object(all));
    }
    changed
}

pub struct SentTabsAdapter {
    cx: CycleContext,
    profile: ProfileId,
    scope: String,
}

impl SentTabsAdapter {
    pub fn new(cx: &CycleContext, profile: &ProfileId) -> Self {
        let scope = cx
            .doc
            .lock()
            .profiles
            .get(profile.as_str())
            .map(|l| profile_scope(&l.sync_id))
            .unwrap_or_default();
        SentTabsAdapter {
            cx: cx.clone(),
            profile: profile.clone(),
            scope,
        }
    }

    fn deliver(&self, arrived: &[(String, SendRecord)]) -> Option<Vec<String>> {
        deliver_sent_tabs(&self.cx, &self.profile, arrived)
    }
}

impl Adapter for SentTabsAdapter {
    fn prefix(&self) -> &str {
        SEND
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let device = self.cx.device_id.clone();
        let now = cx.now;
        let (mut outgoing, mut received) = ledger_of(&self.cx.doc.lock(), &self.scope);
        let mut values = IndexMap::new();
        for (key, send) in outgoing.clone() {
            let at = send_record(Some(&send)).map_or(0, |s| s.at);
            if cx.known(&key) {
                if !cx.queued(&key) {
                    outgoing.shift_remove(&key);
                }
            } else if now - at >= SEND_KEPT_MS {
                outgoing.shift_remove(&key);
            } else {
                values.insert(key, send);
            }
        }
        let awaits_receipt = |key: &str| {
            !cx.known(key)
                || [cx.base(key), cx.remote(key).cloned()]
                    .iter()
                    .any(|v| send_record(v.as_ref()).is_some_and(|s| s.to == device))
        };
        for (key, at) in received.clone() {
            let at = at.as_i64().unwrap_or(0);
            if (cx.known(&key) && cx.remote(&key).is_some_and(Value::is_null) && !cx.queued(&key))
                || (now - at > RECEIVED_KEPT_MS && !awaits_receipt(&key))
            {
                received.shift_remove(&key);
            }
        }
        let mut ignored: HashSet<String> = HashSet::new();
        let mut pending: Vec<(String, SendRecord)> = Vec::new();
        for key in cx.base_keys(SEND) {
            let ignore = match send_record(cx.base(&key).as_ref()) {
                None => true,
                Some(send) if send.to == device && send.from != device => {
                    if received.contains_key(&key) {
                        false
                    } else if sendable_url(&send.u) {
                        pending.push((key.clone(), send));
                        false
                    } else {
                        received.insert(key.clone(), Value::from(now));
                        false
                    }
                }
                Some(send) if send.to == device => !received.contains_key(&key),
                Some(send) if send.from == device => now - send.at < SEND_KEPT_MS,
                Some(_) => true,
            };
            if ignore {
                ignored.insert(key);
            }
        }
        if !pending.is_empty() {
            pending.sort_by(|a, b| a.1.at.cmp(&b.1.at).then(a.0.cmp(&b.0)));
            let delivered: HashSet<String> = self
                .deliver(&pending)
                .unwrap_or_default()
                .into_iter()
                .collect();
            for (key, _) in pending {
                if delivered.contains(&key) {
                    received.insert(key, Value::from(now));
                } else {
                    ignored.insert(key);
                }
            }
        }
        store_ledger(&mut self.cx.doc.lock(), &self.scope, outgoing, received);
        let doc = self.cx.doc.clone();
        let scope = self.scope.clone();
        Some(
            Extraction::of(values)
                .ignoring(move |key| ignored.contains(key))
                .on_published(move |keys| {
                    let mut doc = doc.lock();
                    let (mut outgoing, received) = ledger_of(&doc, &scope);
                    for key in keys {
                        outgoing.shift_remove(key);
                    }
                    store_ledger(&mut doc, &scope, outgoing, received);
                }),
        )
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let device = self.cx.device_id.clone();
        let (outgoing, mut received) = ledger_of(&self.cx.doc.lock(), &self.scope);
        let mut arrived: Vec<(String, SendRecord)> = Vec::new();
        let mut unusable = Vec::new();
        for key in changed {
            let Some(send) = send_record(visible.get(key)) else {
                continue;
            };
            if send.to != device || send.from == device || received.contains_key(key) {
                continue;
            }
            if sendable_url(&send.u) {
                arrived.push((key.clone(), send));
            } else {
                unusable.push(key.clone());
            }
        }
        arrived.sort_by(|a, b| a.1.at.cmp(&b.1.at).then(a.0.cmp(&b.0)));
        let mut all = true;
        if !arrived.is_empty() {
            let Some(delivered) = self.deliver(&arrived) else {
                return false;
            };
            all = delivered.len() == arrived.len();
            for key in &delivered {
                received.insert(key.clone(), Value::from(records.now));
                records.landed(key);
            }
        } else {
            let anchor_slot = sent_tab_anchor_slot(&self.profile);
            let mut memory = self.cx.memory.lock();
            let saved = memory.slot::<SentTabAnchors>(&anchor_slot);
            saved.deferred_keys.retain(|key| {
                !received.contains_key(key)
                    && send_record(visible.get(key)).is_some_and(|send| {
                        send.to == device && send.from != device && sendable_url(&send.u)
                    })
            });
            if saved.deferred_keys.is_empty() {
                saved.clear();
            }
        }
        for key in unusable {
            received.insert(key.clone(), Value::from(records.now));
            records.landed(&key);
        }
        store_ledger(&mut self.cx.doc.lock(), &self.scope, outgoing, received);
        all
    }
}

fn front_window_showing(state: &BrowserState, profile: &ProfileId) -> Option<WindowId> {
    let mut order: Vec<&WindowId> = state.focus_order.iter().collect();
    for id in state.window_order.iter() {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    order
        .into_iter()
        .find(|id| {
            state
                .windows
                .get(*id)
                .is_some_and(|w| w.kind == WindowKind::Main && w.profile_id == *profile)
        })
        .cloned()
}

fn host_of(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .map(|_| &url[url.find("://").map_or(0, |i| i + 3)..]);
    let Some(rest) = rest else {
        return url.to_owned();
    };
    let rest = rest
        .strip_prefix("www.")
        .or_else(|| rest.strip_prefix("WWW."))
        .unwrap_or(rest);
    let end = rest.find(['/', '?', '#', ':']).unwrap_or(rest.len());
    if end == 0 {
        url.to_owned()
    } else {
        rest[..end].to_owned()
    }
}

pub fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

pub fn received_toast_text(
    senders: &[(DeviceKind, String)],
    last: &SendRecord,
    count: usize,
) -> (String, Option<String>, &'static str) {
    let labels: Vec<String> = senders
        .iter()
        .map(|(kind, name)| device_label(*kind, name))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let from = if labels.len() == 1 {
        labels[0].clone()
    } else {
        "Your Devices".to_owned()
    };
    let title = if count == 1 {
        format!("Tab from {from}")
    } else {
        format!("{} from {from}", plural(count, "Tab"))
    };
    let message = (count == 1).then(|| {
        if last.t.is_empty() {
            host_of(&last.u)
        } else {
            last.t.clone()
        }
    });
    let icon = match (labels.len(), senders.last()) {
        (1, Some((kind, name))) => device_symbol(*kind, name),
        _ => "macbook.and.iphone",
    };
    (title, message, icon)
}

type Opened = (WindowId, TabId, SendRecord, DeviceKind, String);

#[derive(Clone, Default)]
struct SentTabAnchors {
    deferred_keys: HashSet<String>,
    opened_by_window: std::collections::HashMap<WindowId, Vec<TabId>>,
}

impl SentTabAnchors {
    fn clear(&mut self) {
        self.deferred_keys.clear();
        self.opened_by_window.clear();
    }
}

fn sent_tab_anchor_slot(profile: &ProfileId) -> String {
    format!("sent_tab_anchors:{profile}")
}

pub fn deliver_sent_tabs(
    cx: &CycleContext,
    profile: &ProfileId,
    arrived: &[(String, SendRecord)],
) -> Option<Vec<String>> {
    if cx.host.quitting() || !cx.host.state().profiles.contains_key(profile) {
        return None;
    }
    let devices: std::collections::HashMap<String, Value> = cx
        .app_records
        .iter()
        .filter(|(k, r)| k.starts_with(DEVICE) && !r.v.is_null())
        .map(|(k, r)| (k[DEVICE.len()..].to_owned(), r.v.clone()))
        .collect();
    let mut delivered: Vec<String> = Vec::new();
    let mut opened: Vec<Opened> = Vec::new();
    let anchor_slot = sent_tab_anchor_slot(profile);
    let mut opened_by_window: std::collections::HashMap<WindowId, Vec<TabId>> = {
        let mut memory = cx.memory.lock();
        let saved = memory.slot::<SentTabAnchors>(&anchor_slot);
        if arrived
            .iter()
            .any(|(key, _)| saved.deferred_keys.contains(key))
        {
            saved.opened_by_window.clone()
        } else {
            std::collections::HashMap::new()
        }
    };
    let mut blocked_at: Option<usize> = None;
    for (idx, (key, send)) in arrived.iter().enumerate() {
        let state = cx.host.state();
        let sender = devices.get(&send.from);
        let name = sender
            .and_then(|s| s.get("n"))
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .unwrap_or("Unknown Device")
            .to_owned();
        let outcome = match front_window_showing(&state, profile) {
            Some(window) => {
                let after = opened_by_window.get(&window).and_then(|chain| {
                    let w = state.windows.get(&window)?;
                    chain
                        .iter()
                        .rev()
                        .find(|id| {
                            w.tab_ids.contains(id)
                                && !state.in_pinned_container(id.as_str())
                                && state
                                    .tabs
                                    .get(*id)
                                    .is_some_and(|t| &t.profile_id == profile)
                        })
                        .cloned()
                });
                cx.host
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(send.u.clone()),
                            profile: Some(profile.clone()),
                            background: true,
                            after,
                            ..NewTab::default()
                        },
                    })
                    .map(|o| o.tab.map(|t| (window, t)))
            }
            None => cx
                .host
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: Some(profile.clone()),
                    url: Some(send.u.clone()),
                    frame: None,
                })
                .map(|o| {
                    let window = o.window?;
                    let tab = o.tab.or_else(|| {
                        cx.host
                            .state()
                            .windows
                            .get(&window)
                            .and_then(|w| w.active_tab_ids.get(profile).cloned())
                    })?;
                    Some((window, tab))
                }),
        };
        match outcome {
            Ok(Some((window, tab))) => {
                delivered.push(key.clone());
                opened_by_window
                    .entry(window.clone())
                    .or_default()
                    .push(tab.clone());
                opened.push((
                    window,
                    tab,
                    send.clone(),
                    summary::device_kind_of(sender),
                    name,
                ));
            }
            Ok(None) => {
                delivered.push(key.clone());
            }
            Err(_) => {
                blocked_at = Some(idx);
                break;
            }
        }
    }
    {
        let mut memory = cx.memory.lock();
        let saved = memory.slot::<SentTabAnchors>(&anchor_slot);
        match blocked_at {
            Some(idx) => {
                saved.deferred_keys = arrived[idx..].iter().map(|(k, _)| k.clone()).collect();
                saved.opened_by_window = opened_by_window;
            }
            None => saved.clear(),
        }
    }
    let mut by_window: IndexMap<WindowId, Vec<&Opened>> = IndexMap::new();
    for entry in &opened {
        by_window.entry(entry.0.clone()).or_default().push(entry);
    }
    let now = ardia_state::store::now_ms();
    for (window, tabs) in by_window {
        let Some(last) = tabs.last() else { continue };
        let senders: Vec<(DeviceKind, String)> = tabs.iter().map(|t| (t.3, t.4.clone())).collect();
        let (title, message, icon) = received_toast_text(&senders, &last.2, tabs.len());
        let text = match message {
            Some(message) => format!("{title}\n{message}"),
            None => title,
        };
        let toast = Toast {
            id: ardia_state::windows::next_toast_id(),
            kind: ToastKind::Info,
            message: text,
            action: Some(format!("{SHOW_TAB_ACTION}{}", last.1)),
            icon: Some(icon.to_owned()),
            created_at: now,
            expires_at: Some(now + ardia_state::windows::TOAST_ACTION_MS),
        };
        let _ = cx.host.dispatch(Action::PushToast { window, toast });
    }
    Some(delivered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_and_toasts_read_like_the_old_app() {
        assert!(sendable_url("https://example.com"));
        assert!(!sendable_url("https:// x"));
        assert!(!sendable_url("file:///etc"));
        assert!(!sendable_url("https://\u{feff}bom.example/"));
        assert!(!sendable_url("HTTP://\u{a0}x.example/"));
        assert!(!sendable_url("https://"));
        assert!(sendable_url("HTTPS://Example.com/a b"));
        assert!(sendable_url(&format!(
            "https://e.example/{}",
            "é".repeat(4000)
        )));
        assert!(!sendable_url(&format!(
            "https://e.example/{}",
            "a".repeat(8192)
        )));
        let send = SendRecord {
            u: "https://www.example.com/a".into(),
            t: String::new(),
            to: "A".into(),
            from: "B".into(),
            at: 1,
        };
        assert_eq!(send_record(Some(&send.to_value())), Some(send.clone()));
        assert_eq!(
            received_toast_text(&[(DeviceKind::Phone, "x".into())], &send, 1),
            (
                "Tab from iPhone".into(),
                Some("example.com".into()),
                "iphone"
            )
        );
        let two = [
            (DeviceKind::Phone, "x".into()),
            (DeviceKind::Mac, "Ann’s MacBook Air".into()),
        ];
        assert_eq!(
            received_toast_text(&two, &send, 2),
            (
                "2 Tabs from Your Devices".into(),
                None,
                "macbook.and.iphone"
            )
        );
    }

    #[test]
    fn deliver_sent_tabs_preserves_batch_order_across_positions() {
        use ardia_state::settings::NewTabPosition;
        for (label, position, setup) in [
            ("top", NewTabPosition::Top, "plain"),
            ("next-group", NewTabPosition::NextToCurrent, "group"),
            ("next-split", NewTabPosition::NextToCurrent, "split"),
            ("bottom", NewTabPosition::Bottom, "plain"),
        ] {
            let mut state = BrowserState::from_session(Default::default(), 1);
            std::sync::Arc::make_mut(&mut state.settings).new_tab_position = position;
            let profile = state.last_active_profile();
            let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
            let win = cx
                .host
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: Some(profile.clone()),
                    url: Some("https://existing-a.example/".into()),
                    frame: None,
                })
                .expect("window")
                .window
                .expect("window id");
            let existing_a = cx.host.state().windows[&win].tab_ids[0].clone();
            let existing_b = cx
                .host
                .dispatch(Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://existing-b.example/".into()),
                        profile: Some(profile.clone()),
                        ..NewTab::default()
                    },
                })
                .expect("existing b")
                .tab
                .expect("existing b id");
            match setup {
                "group" => {
                    let _ = cx.host.dispatch(Action::GroupTabs {
                        tabs: vec![existing_a.clone(), existing_b],
                        name: "G".into(),
                        pinned: false,
                    });
                    let _ = cx.host.dispatch(Action::ActivateTab { tab: existing_a });
                }
                "split" => {
                    let _ = cx.host.dispatch(Action::SplitTabs {
                        tabs: vec![existing_a.clone(), existing_b],
                        orientation: ardia_state::model::Orientation::Horizontal,
                    });
                    let _ = cx.host.dispatch(Action::ActivateTab { tab: existing_a });
                }
                _ => {}
            }
            let arrived: Vec<(String, SendRecord)> = [
                "https://one.example/",
                "https://two.example/",
                "https://three.example/",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, url)| {
                (
                    format!("s-{i}"),
                    SendRecord {
                        u: url.into(),
                        t: String::new(),
                        to: "mac-a".into(),
                        from: "phone".into(),
                        at: 100 + i as i64,
                    },
                )
            })
            .collect();
            assert_eq!(
                deliver_sent_tabs(&cx, &profile, &arrived),
                Some(vec!["s-0".into(), "s-1".into(), "s-2".into()]),
                "case={label}"
            );
            let snap = cx.host.state();
            let received_urls: Vec<&str> = snap.windows[&win]
                .tab_ids
                .iter()
                .map(|id| snap.tabs[id].url.as_str())
                .filter(|u| !u.starts_with("https://existing-"))
                .collect();
            assert_eq!(
                received_urls,
                vec![
                    "https://one.example/",
                    "https://two.example/",
                    "https://three.example/",
                ],
                "case={label}"
            );
        }
    }

    #[test]
    fn new_tab_after_tracks_moved_anchor_live_at_dispatch() {
        let mut state = BrowserState::from_session(Default::default(), 1);
        std::sync::Arc::make_mut(&mut state.settings).new_tab_position =
            ardia_state::settings::NewTabPosition::Top;
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://e1.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let e1 = cx.host.state().windows[&win].tab_ids[0].clone();
        let e2 = cx
            .host
            .dispatch(Action::NewTab {
                window: win.clone(),
                tab: NewTab {
                    url: Some("https://e2.example/".into()),
                    profile: Some(profile.clone()),
                    after: Some(e1.clone()),
                    ..NewTab::default()
                },
            })
            .expect("e2")
            .tab
            .expect("e2 id");
        let first = cx
            .host
            .dispatch(Action::NewTab {
                window: win.clone(),
                tab: NewTab {
                    url: Some("https://first.example/".into()),
                    profile: Some(profile.clone()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("first")
            .tab
            .expect("first id");
        cx.host
            .dispatch(Action::ArrangeTabs {
                window: win.clone(),
                tabs: vec![e1, e2, first.clone()],
                moved: vec![first.clone()],
            })
            .expect("move first to end");
        cx.host
            .dispatch(Action::NewTab {
                window: win.clone(),
                tab: NewTab {
                    url: Some("https://second.example/".into()),
                    profile: Some(profile),
                    background: true,
                    after: Some(first),
                    ..NewTab::default()
                },
            })
            .expect("second");
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://e1.example/",
                "https://e2.example/",
                "https://first.example/",
                "https://second.example/",
            ]
        );
    }

    #[test]
    fn sent_tabs_apply_keeps_failed_send_unreceived_and_preserves_fifo_order_on_retry() {
        use std::sync::atomic::Ordering;

        let state = BrowserState::from_session(Default::default(), 1);
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://existing.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let key1 = format!("{SEND}one");
        let key2 = format!("{SEND}two");
        let mut visible = IndexMap::new();
        visible.insert(
            key1.clone(),
            SendRecord {
                u: "https://one.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 100,
            }
            .to_value(),
        );
        visible.insert(
            key2.clone(),
            SendRecord {
                u: "https://two.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 200,
            }
            .to_value(),
        );
        let changed: IndexSet<String> = [key1.clone(), key2.clone()].into_iter().collect();
        let mut adapter = SentTabsAdapter::new(&cx, &profile);

        let scope = ardia_state::sync_engine::ScopeState::default();
        let never_held = || false;
        cx.host.unanswered.store(1, Ordering::Release);
        let first_records = ApplyRecords::new(&scope, 1000, 0, false, &never_held);
        assert!(
            !adapter.apply(&visible, &changed, &first_records),
            "failed first send must stop later sends and return false for retry"
        );
        let (_, received_after_first) = ledger_of(&cx.doc.lock(), &adapter.scope);
        assert!(
            !received_after_first.contains_key(&key1),
            "failed send must stay unreceived"
        );
        assert!(
            !received_after_first.contains_key(&key2),
            "later send must not overtake failed earlier send"
        );

        let retry_records = ApplyRecords::new(&scope, 2000, 0, false, &never_held);
        assert!(
            adapter.apply(&visible, &changed, &retry_records),
            "retry must succeed once the host answers"
        );
        let (_, received_after_retry) = ledger_of(&cx.doc.lock(), &adapter.scope);
        assert!(received_after_retry.contains_key(&key1));
        assert!(received_after_retry.contains_key(&key2));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://existing.example/",
                "https://one.example/",
                "https://two.example/",
            ]
        );
    }

    #[test]
    fn sent_tabs_apply_marks_rule_cancelled_send_received() {
        use std::sync::atomic::Ordering;

        let state = BrowserState::from_session(Default::default(), 1);
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://existing.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let key1 = format!("{SEND}cancelled");
        let key2 = format!("{SEND}allowed");
        let mut visible = IndexMap::new();
        visible.insert(
            key1.clone(),
            SendRecord {
                u: "https://blocked.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 100,
            }
            .to_value(),
        );
        visible.insert(
            key2.clone(),
            SendRecord {
                u: "https://allowed.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 200,
            }
            .to_value(),
        );
        let changed: IndexSet<String> = [key1.clone(), key2.clone()].into_iter().collect();
        let mut adapter = SentTabsAdapter::new(&cx, &profile);
        let scope = ardia_state::sync_engine::ScopeState::default();
        let never_held = || false;
        cx.host.empty_outcome.store(1, Ordering::Release);
        let records = ApplyRecords::new(&scope, 1000, 0, false, &never_held);
        assert!(
            adapter.apply(&visible, &changed, &records),
            "rule-cancelled send returns Ok(Outcome::default()) and must complete without retry"
        );
        let (_, received) = ledger_of(&cx.doc.lock(), &adapter.scope);
        assert!(received.contains_key(&key1));
        assert!(received.contains_key(&key2));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec!["https://existing.example/", "https://allowed.example/"]
        );
    }

    #[test]
    fn sent_tabs_partial_retry_under_top_keeps_anchor_after_first_tab() {
        use std::sync::atomic::Ordering;

        let mut state = BrowserState::from_session(Default::default(), 1);
        std::sync::Arc::make_mut(&mut state.settings).new_tab_position =
            ardia_state::settings::NewTabPosition::Top;
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://existing.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let key_a = format!("{SEND}a");
        let key_b = format!("{SEND}b");
        let key_c = format!("{SEND}c");
        let mut visible = IndexMap::new();
        for (key, url, at) in [
            (&key_a, "https://a.example/", 100),
            (&key_b, "https://b.example/", 200),
            (&key_c, "https://c.example/", 300),
        ] {
            visible.insert(
                key.clone(),
                SendRecord {
                    u: url.into(),
                    t: String::new(),
                    to: "mac-a".into(),
                    from: "phone".into(),
                    at,
                }
                .to_value(),
            );
        }
        let changed: IndexSet<String> = [key_a.clone(), key_b.clone(), key_c.clone()]
            .into_iter()
            .collect();
        let mut adapter = SentTabsAdapter::new(&cx, &profile);
        let scope = ardia_state::sync_engine::ScopeState::default();
        let never_held = || false;

        cx.host.fail_on_call.store(2, Ordering::Release);
        let first = ApplyRecords::new(&scope, 1000, 0, false, &never_held);
        assert!(
            !adapter.apply(&visible, &changed, &first),
            "batch failing on B must return false for retry"
        );
        let (_, received_first) = ledger_of(&cx.doc.lock(), &adapter.scope);
        assert!(received_first.contains_key(&key_a));
        assert!(!received_first.contains_key(&key_b));
        assert!(!received_first.contains_key(&key_c));

        let retry = ApplyRecords::new(&scope, 2000, 0, false, &never_held);
        assert!(
            adapter.apply(&visible, &changed, &retry),
            "retry must deliver B and C after A"
        );
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
                "https://existing.example/",
            ]
        );

        let key_d = format!("{SEND}d");
        visible.insert(
            key_d.clone(),
            SendRecord {
                u: "https://d.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 400,
            }
            .to_value(),
        );
        let next_changed: IndexSet<String> = [key_d].into_iter().collect();
        let next_records = ApplyRecords::new(&scope, 3000, 0, false, &never_held);
        assert!(adapter.apply(&visible, &next_changed, &next_records));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://d.example/",
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
                "https://existing.example/",
            ]
        );
    }

    #[test]
    fn sent_tabs_retry_clears_expired_anchor_and_falls_back_through_opened_chain() {
        use std::sync::atomic::Ordering;

        let mut state = BrowserState::from_session(Default::default(), 1);
        std::sync::Arc::make_mut(&mut state.settings).new_tab_position =
            ardia_state::settings::NewTabPosition::Top;
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://existing.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let mut adapter = SentTabsAdapter::new(&cx, &profile);
        let scope = ardia_state::sync_engine::ScopeState::default();
        let never_held = || false;

        let key_a = format!("{SEND}chain-a");
        let key_b = format!("{SEND}chain-b");
        let key_c = format!("{SEND}chain-c");
        let mut visible = IndexMap::new();
        for (key, url, at) in [
            (&key_a, "https://a.example/", 100),
            (&key_b, "https://b.example/", 200),
            (&key_c, "https://c.example/", 300),
        ] {
            visible.insert(
                key.clone(),
                SendRecord {
                    u: url.into(),
                    t: String::new(),
                    to: "mac-a".into(),
                    from: "phone".into(),
                    at,
                }
                .to_value(),
            );
        }
        let changed: IndexSet<String> = [key_a, key_b, key_c].into_iter().collect();
        cx.host.fail_on_call.store(3, Ordering::Release);
        assert!(!adapter.apply(
            &visible,
            &changed,
            &ApplyRecords::new(&scope, 1000, 0, false, &never_held),
        ));
        let tab_b = cx
            .host
            .state()
            .tabs
            .values()
            .find(|t| t.url == "https://b.example/")
            .map(|t| t.id.clone())
            .expect("tab b");
        cx.host
            .dispatch(Action::CloseTabs {
                tabs: vec![tab_b],
                last_closes_window: false,
            })
            .expect("close b");
        assert!(adapter.apply(
            &visible,
            &changed,
            &ApplyRecords::new(&scope, 2000, 0, false, &never_held),
        ));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://a.example/",
                "https://c.example/",
                "https://existing.example/",
            ],
            "closing B before retry must fall back to A in the saved anchor chain"
        );

        let key_d = format!("{SEND}exp-d");
        let key_e = format!("{SEND}exp-e");
        visible.insert(
            key_d.clone(),
            SendRecord {
                u: "https://d.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 400,
            }
            .to_value(),
        );
        visible.insert(
            key_e.clone(),
            SendRecord {
                u: "https://e.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 500,
            }
            .to_value(),
        );
        let de_changed: IndexSet<String> = [key_d, key_e.clone()].into_iter().collect();
        cx.host.fail_on_call.store(2, Ordering::Release);
        assert!(!adapter.apply(
            &visible,
            &de_changed,
            &ApplyRecords::new(&scope, 3000, 0, false, &never_held),
        ));
        visible.shift_remove(&key_e);
        assert!(adapter.apply(
            &visible,
            &IndexSet::new(),
            &ApplyRecords::new(&scope, 4000, 0, false, &never_held),
        ));
        let key_f = format!("{SEND}fresh-f");
        visible.insert(
            key_f.clone(),
            SendRecord {
                u: "https://f.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 600,
            }
            .to_value(),
        );
        assert!(adapter.apply(
            &visible,
            &[key_f].into_iter().collect(),
            &ApplyRecords::new(&scope, 5000, 0, false, &never_held),
        ));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://f.example/",
                "https://d.example/",
                "https://a.example/",
                "https://c.example/",
                "https://existing.example/",
            ],
            "once failed send E expires, unrelated send F must open at Top instead of below D"
        );
    }

    #[test]
    fn sent_tabs_apply_unrelated_device_update_keeps_retry_anchor_for_pending_send() {
        use std::sync::atomic::Ordering;

        let mut state = BrowserState::from_session(Default::default(), 1);
        std::sync::Arc::make_mut(&mut state.settings).new_tab_position =
            ardia_state::settings::NewTabPosition::Top;
        let profile = state.last_active_profile();
        let (cx, _) = super::super::data_engine::fake::context(state, "mac-a");
        let win = cx
            .host
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some("https://existing.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        let mut adapter = SentTabsAdapter::new(&cx, &profile);
        let scope = ardia_state::sync_engine::ScopeState::default();
        let never_held = || false;

        let key_a = format!("{SEND}pend-a");
        let key_b = format!("{SEND}pend-b");
        let key_other = format!("{SEND}other-device");
        let mut visible = IndexMap::new();
        visible.insert(
            key_a.clone(),
            SendRecord {
                u: "https://a.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 100,
            }
            .to_value(),
        );
        visible.insert(
            key_b.clone(),
            SendRecord {
                u: "https://b.example/".into(),
                t: String::new(),
                to: "mac-a".into(),
                from: "phone".into(),
                at: 200,
            }
            .to_value(),
        );
        cx.host.fail_on_call.store(2, Ordering::Release);
        assert!(!adapter.apply(
            &visible,
            &[key_a, key_b.clone()].into_iter().collect(),
            &ApplyRecords::new(&scope, 1000, 0, false, &never_held),
        ));

        visible.insert(
            key_other.clone(),
            SendRecord {
                u: "https://other.example/".into(),
                t: String::new(),
                to: "mac-b".into(),
                from: "phone".into(),
                at: 300,
            }
            .to_value(),
        );
        assert!(adapter.apply(
            &visible,
            &[key_other].into_iter().collect(),
            &ApplyRecords::new(&scope, 2000, 0, false, &never_held),
        ));

        assert!(adapter.apply(
            &visible,
            &[key_b].into_iter().collect(),
            &ApplyRecords::new(&scope, 3000, 0, false, &never_held),
        ));
        let snap = cx.host.state();
        let urls: Vec<&str> = snap.windows[&win]
            .tab_ids
            .iter()
            .map(|id| snap.tabs[id].url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://a.example/",
                "https://b.example/",
                "https://existing.example/",
            ],
            "unrelated sync update for another device must not clear A's anchor while B is still pending"
        );
    }
}
