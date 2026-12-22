use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ardia_state::actions::{Action, PageUpdate};
use ardia_state::new_tab_extensions::{
    NewTabCandidate, NewTabChoice, NewTabExtensions, NewTabPlace, NewTabVia, is_extension_id,
    new_tab_override_ranks, new_tab_place, same_page_address,
};
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::state::BrowserState;
use ardia_state::tabs::{Tab, is_blank_address};
use ardia_state::windows::WindowKind;
use ardia_state::{ContainerId, ProfileId, SplitId, TabId, WindowId};
use futures::channel::oneshot;
use serde_json::Value;

use crate::coordinator::{AppCoordinator, HomeDocument, HomeOverNewTab};
use crate::counted::Token;

mod waiters;

const MAX_PREFERENCES_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct PendingHomeOrigin {
    pub(crate) tab: TabId,
    window: WindowId,
    window_gen: u64,
    profile: ProfileId,
    tab_gen: u64,
    profile_folder: String,
    container: Option<ContainerId>,
    in_pinned: bool,
    split: Option<SplitId>,
    navigation: u64,
    history: (bool, bool),
    stage: Option<NewTabHome>,
}

impl PendingHomeOrigin {
    pub(crate) fn capture(state: &BrowserState, tab: &Tab) -> Self {
        Self {
            tab: tab.id.clone(),
            window: tab.window_id.clone(),
            window_gen: tab.live.window_generation,
            profile: tab.profile_id.clone(),
            tab_gen: tab.profile_generation,
            profile_folder: crate::reconcile::canonical_profile_folder(state, &tab.profile_id),
            container: tab.container_id.clone(),
            in_pinned: state.in_pinned_container(tab.id.as_str()),
            split: state.split_of(tab.id.as_str()).map(|s| s.id.clone()),
            navigation: tab.page.nav_seq,
            history: (tab.live.can_go_back, tab.live.can_go_forward),
            stage: tab.live.new_tab_home,
        }
    }

    pub(crate) fn still_blank(&self, tab: &Tab) -> bool {
        (is_blank_address(&tab.url) || ardia_state::tabs::is_new_tab_url(&tab.url))
            && tab.page.nav_seq == self.navigation
            && tab.live.navigation.is_none()
            && tab.page.pending_restore().is_none()
            && (tab.live.can_go_back, tab.live.can_go_forward) == self.history
            && tab.live.new_tab_home == self.stage
    }

    pub(crate) fn same_origin(&self, state: &BrowserState) -> bool {
        let owner = if self.profile.is_incognito() {
            self.profile.incognito_original()
        } else {
            self.profile.clone()
        };
        state.profiles.contains_key(&owner)
            && crate::reconcile::canonical_profile_folder(state, &self.profile)
                == self.profile_folder
            && state.tab(self.tab.as_str()).is_some_and(|tab| {
                self.still_blank(tab)
                    && tab.window_id == self.window
                    && tab.live.window_generation == self.window_gen
                    && tab.profile_id == self.profile
                    && tab.profile_generation == self.tab_gen
                    && tab.container_id == self.container
                    && state.in_pinned_container(self.tab.as_str()) == self.in_pinned
                    && state.split_of(self.tab.as_str()).map(|s| &s.id) == self.split.as_ref()
            })
    }

    pub(crate) fn can_hold_home_marker(&self, state: &BrowserState) -> bool {
        self.same_origin(state) && !self.in_pinned && self.split.is_none()
    }
}

struct LateHome {
    origin: PendingHomeOrigin,
    consent: Token,
}

#[derive(Default)]
pub struct NewTabPages {
    book: NewTabExtensions<LateHome>,
    override_tabs: HashMap<TabId, String>,
    wait_expiry_due: Option<std::time::Instant>,
    auto_home_cancels: HashMap<TabId, Arc<AtomicBool>>,
}

impl NewTabPages {
    pub(crate) fn cancel_waiter(&mut self, tab: &TabId) {
        self.book.cancel_waiter(|late| &late.origin.tab == tab);
    }

    pub(crate) fn note_opened(&mut self, tab: &TabId, choice: &NewTabChoice) {
        if choice.via == Some(NewTabVia::Override)
            && let Some(url) = &choice.url
        {
            self.override_tabs.insert(tab.clone(), url.clone());
        }
    }

    pub(crate) fn note_typed(&mut self, tab: &TabId, input: &str, current: Option<&str>) {
        let typed_home = |url: &str| same_page_address(input, url);
        if self
            .override_tabs
            .get(tab)
            .is_some_and(|recorded| typed_home(recorded) || current.is_some_and(typed_home))
        {
            self.override_tabs.remove(tab);
        }
    }

    pub(crate) fn keep_tabs(&mut self, open: impl Fn(&TabId) -> bool) {
        self.override_tabs.retain(|tab, _| open(tab));
        self.book.cancel_waiter(|late| !open(&late.origin.tab));
        self.retain_auto_home_cancels(&open);
    }

    #[cfg(test)]
    pub(crate) fn override_tab_count(&self) -> usize {
        self.override_tabs.len()
    }

    pub fn has_waiter(&self, profile: &ProfileId) -> bool {
        self.book.has_waiter(profile)
    }

    pub fn forget_profile(&mut self, profile: &ProfileId) -> Vec<TabId> {
        self.book
            .forget_profile(profile)
            .into_iter()
            .map(|late| late.origin.tab)
            .collect()
    }

    pub(crate) fn forget_extension_list(&mut self, profile: &ProfileId) {
        self.book.forget_list(profile);
    }

    #[cfg(test)]
    pub(crate) fn set_list(&mut self, profile: ProfileId, list: Vec<NewTabCandidate>) {
        let _ = self.book.set_list(profile, list, std::time::Instant::now());
    }
}

pub(crate) fn store_folder(profile_dir: &Path, id: &str, version: Option<&str>) -> Option<PathBuf> {
    let version = version.filter(|v| !v.is_empty())?;
    if !is_extension_id(id) {
        return None;
    }
    let dir = profile_dir.join("Extensions").join(id);
    let prefix = format!("{version}_");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(&prefix))
        .collect();
    names.sort();
    names.first().map(|name| dir.join(name))
}

fn preferences(profile_dir: &Path) -> Value {
    let path = profile_dir.join("Preferences");
    crate::opened_file::read_regular(
        &path,
        MAX_PREFERENCES_BYTES,
        crate::opened_file::Links::Follow,
    )
    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    .unwrap_or(Value::Null)
}

pub fn new_tab_candidates(reply: &Value, profile_dir: Option<&Path>) -> Vec<NewTabCandidate> {
    let rows = reply
        .get("extensions")
        .or(Some(reply))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let ranks = profile_dir
        .map(|dir| new_tab_override_ranks(&preferences(dir)))
        .unwrap_or_default();
    let mut named: Vec<(String, NewTabCandidate)> = rows
        .iter()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?.to_owned();
            let folder = row
                .get("path")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    profile_dir.and_then(|dir| {
                        store_folder(dir, &id, row.get("version").and_then(Value::as_str))
                    })
                });
            let new_tab_page = folder
                .as_deref()
                .and_then(crate::extension_package::new_tab_page);
            let new_tab_rank = new_tab_page.as_ref().and_then(|_| ranks.get(&id).copied());
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase();
            Some((
                name,
                NewTabCandidate {
                    enabled: row.get("enabled").and_then(Value::as_bool) == Some(true),
                    id,
                    new_tab_page,
                    new_tab_rank,
                },
            ))
        })
        .collect();
    named.sort_by(|a, b| a.0.cmp(&b.0));
    named.into_iter().map(|(_, candidate)| candidate).collect()
}

pub async fn read_new_tab_candidates(
    reply: Option<Value>,
    profile_dir: String,
) -> Option<Vec<NewTabCandidate>> {
    let reply = reply?;
    let (found, read) = oneshot::channel();
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("new-tab-extensions".into())
        .spawn(move || {
            let _counting = carried.enter();
            let dir = Some(PathBuf::from(profile_dir)).filter(|dir| !dir.as_os_str().is_empty());
            let _ = found.send(new_tab_candidates(&reply, dir.as_deref()));
        });
    if let Err(problem) = spawned {
        log::warn!("the New Tab extensions weren't read: {problem}");
        return None;
    }
    read.await.ok()
}

pub(crate) fn shows_bare_new_tab(tab: &Tab) -> bool {
    ardia_state::tabs::is_new_tab_url(&tab.url)
        && tab.live.navigation.is_none()
        && tab.page.pending_restore().is_none()
}

pub(crate) fn stale_home_placeholder(tab: &Tab, url: &str) -> bool {
    if tab.live.new_tab_home != Some(NewTabHome::Opening) {
        return false;
    }
    let target = tab.live.navigation.as_deref().unwrap_or(&tab.url);
    if target.is_empty() {
        return false;
    }
    if url.is_empty() {
        return true;
    }
    if url == ardia_state::tabs::BLANK_ADDRESS {
        return target != ardia_state::tabs::BLANK_ADDRESS;
    }
    crate::tab_offers::is_chromium_new_tab_page(url)
        && !crate::tab_offers::is_chromium_new_tab_page(target)
}

pub(crate) fn home_after_document_commit(tab: &Tab, url: &str) -> Option<Option<NewTabHome>> {
    match tab.live.new_tab_home {
        Some(NewTabHome::Opening) if !url.is_empty() && !stale_home_placeholder(tab, url) => {
            Some(Some(NewTabHome::Committed))
        }
        Some(NewTabHome::Committed) => Some(None),
        _ => None,
    }
}

fn home_window_profile(state: &BrowserState, profile: Option<ProfileId>) -> ProfileId {
    let focused = state
        .focus_order
        .first()
        .and_then(|id| state.window(id.as_str()))
        .map(|w| {
            if w.profile_id.is_incognito() {
                w.profile_id.incognito_original()
            } else {
                w.profile_id.clone()
            }
        });
    profile
        .or(focused)
        .filter(|p| state.profiles.contains_key(p))
        .unwrap_or_else(|| state.last_active_profile())
}

impl AppCoordinator {
    fn choose_new_tab_page(
        &self,
        state: &BrowserState,
        place: Option<&NewTabPlace>,
    ) -> NewTabChoice {
        let choice = self
            .bridge
            .lock()
            .new_tab_pages
            .book
            .choice(&state.settings, place);
        if choice.waits
            && let Some(place) = place
        {
            self.fetch_extensions(&place.profile);
        }
        if let Some(via) = choice.via {
            ardia_telemetry::counts::count(via.count_field());
        }
        choice
    }

    pub(crate) fn new_tab_page_choice(&self, window: &WindowId) -> NewTabChoice {
        let state = self.store().snapshot();
        let place = new_tab_place(&state, Some(window.as_str()), None);
        self.choose_new_tab_page(&state, place.as_ref())
    }

    pub(crate) fn extension_new_tab_page_in(
        &self,
        window: &WindowId,
        tab: &TabId,
    ) -> Option<String> {
        let state = self.store().snapshot();
        let place = new_tab_place(&state, Some(window.as_str()), None);
        let bridge = self.bridge.lock();
        let pages = &bridge.new_tab_pages;
        let recorded = pages.override_tabs.get(tab)?;
        let choice = pages.book.choice(&state.settings, place.as_ref());
        (choice.via == Some(NewTabVia::Override)).then(|| recorded.clone())
    }

    fn current_new_tab_override(&self, tab: &TabId) -> Option<String> {
        let state = self.store().snapshot();
        let window = state.tab(tab.as_str())?.window_id.clone();
        let place = new_tab_place(&state, Some(window.as_str()), None);
        let choice = self
            .bridge
            .lock()
            .new_tab_pages
            .book
            .choice(&state.settings, place.as_ref());
        choice
            .url
            .filter(|_| choice.via == Some(NewTabVia::Override))
    }

    pub(crate) fn open_home_window_now(&self, profile: Option<ProfileId>) {
        self.try_open_home_window(profile);
    }

    pub(crate) fn try_open_home_window(&self, profile: Option<ProfileId>) -> bool {
        if self.show_held_window_in(profile.as_ref()) {
            return true;
        }
        let state = self.store().snapshot();
        let place = NewTabPlace {
            profile: home_window_profile(&state, profile.clone()),
            private: false,
        };
        let choice = self.choose_new_tab_page(&state, Some(&place));
        let opened = self.dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile,
            url: choice.url.clone(),
            frame: None,
        });
        match opened {
            Ok(outcome) => {
                if let Some(tab) = &outcome.tab {
                    self.note_new_tab_page_opened(tab, &choice);
                }
                if choice.waits
                    && let (Some(window), Some(tab)) = (&outcome.window, &outcome.tab)
                {
                    self.settle_new_tab_page(window, tab);
                }
                outcome.window.is_some()
            }
            Err(problem) => {
                log::debug!("OpenWindow changed nothing: {problem}");
                false
            }
        }
    }

    pub(crate) fn note_new_tab_page_opened(&self, tab: &TabId, choice: &NewTabChoice) {
        self.note_new_tab_page_opened_with(tab, choice, None);
    }

    fn note_new_tab_page_opened_with(
        &self,
        tab: &TabId,
        choice: &NewTabChoice,
        over_new_tab: Option<(ardia_engine::EngineTabId, HomeOverNewTab)>,
    ) {
        if choice.url.is_none() {
            return;
        }
        if let Some(pending) = self.bridge.lock().pending_openings.get_mut(tab) {
            *pending = Some(choice.clone());
            return;
        }
        let Some((stage, internal)) = self.store().read(|state| {
            state
                .tab(tab.as_str())
                .filter(|t| !t.url.is_empty())
                .map(|t| {
                    let target = t.live.navigation.as_deref().unwrap_or(&t.url);
                    let internal = ardia_ui::InternalPage::of(target).is_some();
                    let stage = if internal && t.live.navigation.is_none() {
                        NewTabHome::Committed
                    } else {
                        NewTabHome::Opening
                    };
                    (stage, internal)
                })
        }) else {
            return;
        };
        let base = (!internal)
            .then_some(over_new_tab)
            .flatten()
            .filter(|(bound, _)| self.engine_tab(tab) == Some(*bound))
            .map(|(_, base)| base);
        {
            let mut bridge = self.bridge.lock();
            bridge.new_tab_pages.note_opened(tab, choice);
            bridge.set_home_document(tab, None);
            bridge.set_home_over_new_tab(tab, base);
        }
        let mut update = PageUpdate {
            new_tab_home: Some(Some(stage)),
            ..Default::default()
        };
        if stage == NewTabHome::Committed {
            update.can_go_back = Some(false);
        }
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update,
        });
    }

    pub(crate) fn clear_new_tab_home(&self, tab: &TabId) {
        {
            let mut bridge = self.bridge.lock();
            bridge.set_home_document(tab, None);
            bridge.set_home_over_new_tab(tab, None);
        }
        if self.store().read(|s| {
            s.tab(tab.as_str())
                .is_some_and(|t| t.live.new_tab_home.is_some())
        }) {
            self.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    new_tab_home: Some(None),
                    ..Default::default()
                },
            });
        }
    }

    pub(crate) fn consume_home_over_new_tab(
        &self,
        tab: &TabId,
        engine_tab: ardia_engine::EngineTabId,
    ) -> bool {
        let Some(base) = self.bridge.lock().runtime(tab).engine.home.over_new_tab else {
            return false;
        };
        let Some(engine) = self.engine() else {
            return false;
        };
        let Ok(info) = engine.tab_info(engine_tab) else {
            return false;
        };
        let non_placeholder = !info.committed_url.is_empty()
            && self.store().read(|state| {
                state
                    .tab(tab.as_str())
                    .is_some_and(|listed| !stale_home_placeholder(listed, &info.committed_url))
            });
        let blank_without_counter = info.committed_url == ardia_state::tabs::BLANK_ADDRESS
            && info.committed_origin.is_none();
        let count_ok = match base {
            HomeOverNewTab::Pending => {
                info.committed_document_count == 2
                    || (blank_without_counter && info.committed_document_count == 1)
            }
            HomeOverNewTab::Committed(count) => {
                info.committed_document_count == count + 1
                    || (blank_without_counter && info.committed_document_count == count)
            }
        };
        let matched = count_ok
            && info.can_go_back
            && !info.can_go_forward
            && non_placeholder
            && engine.navigation_entries(engine_tab).is_ok_and(|entries| {
                entries.len() == 2
                    && crate::tab_offers::is_chromium_new_tab_page(&entries[0].url)
                    && entries[1].current
                    && (!blank_without_counter
                        || entries[1].url == ardia_state::tabs::BLANK_ADDRESS)
            });
        if matched {
            self.bridge.lock().set_home_over_new_tab(tab, None);
        }
        matched
    }

    pub(crate) fn same_home_document(&self, tab: &TabId, count: i32) -> bool {
        count > 0
            && self
                .bridge
                .lock()
                .runtime(tab)
                .engine
                .home
                .document
                .is_some_and(|doc| count <= doc.count)
    }

    pub(crate) fn home_document_advanced(&self, tab: &TabId, count: i32) -> bool {
        count > 0
            && self
                .bridge
                .lock()
                .runtime(tab)
                .engine
                .home
                .document
                .is_some_and(|doc| count > doc.count)
    }

    pub(crate) fn current_home_history_index(
        &self,
        engine_tab: ardia_engine::EngineTabId,
    ) -> Option<usize> {
        self.engine()?
            .navigation_entries(engine_tab)
            .ok()?
            .iter()
            .position(|entry| entry.current)
    }

    pub(crate) fn home_history_moved(
        &self,
        tab: &TabId,
        engine_tab: ardia_engine::EngineTabId,
    ) -> bool {
        let Some(expected) = self
            .bridge
            .lock()
            .runtime(tab)
            .engine
            .home
            .document
            .and_then(|doc| doc.history_index)
        else {
            return false;
        };
        self.current_home_history_index(engine_tab)
            .is_some_and(|index| index != expected)
    }

    pub(crate) fn note_committed_home_document(
        &self,
        tab: &TabId,
        engine_tab: ardia_engine::EngineTabId,
        count: i32,
    ) {
        if count <= 0 {
            return;
        }
        if self.store().read(|s| {
            s.tab(tab.as_str())
                .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::Committed))
        }) {
            let history_index = self.current_home_history_index(engine_tab);
            let mut bridge = self.bridge.lock();
            if bridge.runtime(tab).engine.home.document.is_none() {
                bridge.set_home_document(
                    tab,
                    Some(HomeDocument {
                        count,
                        history_index,
                    }),
                );
            }
        }
    }

    pub fn has_new_tab_waiter(&self, profile: &ProfileId) -> bool {
        self.bridge.lock().new_tab_pages.has_waiter(profile)
    }

    pub(crate) fn note_typed_new_tab_page(&self, tab: &TabId, input: &str) {
        if !self
            .bridge
            .lock()
            .new_tab_pages
            .override_tabs
            .contains_key(tab)
        {
            return;
        }
        let current = self.current_new_tab_override(tab);
        self.bridge
            .lock()
            .new_tab_pages
            .note_typed(tab, input, current.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CADRAN: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";
    const SPEED_DIAL: &str = "imfeikbeimbfpmgfkkmjekabdehiiajc";

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ardia-new-tab-pages-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn manifest(folder: &Path, body: &str) {
        std::fs::create_dir_all(folder).expect("folder");
        std::fs::write(folder.join("manifest.json"), body).expect("manifest");
    }

    #[test]
    fn the_override_comes_from_each_manifest_and_the_rank_from_preferences() {
        let profile = scratch("ranks");
        let unpacked = profile.join("unpacked-cadran");
        manifest(
            &unpacked,
            r#"{"name": "Cadran", "chrome_url_overrides": {"newtab": "app/app.html"},}"#,
        );
        manifest(
            &profile.join("Extensions").join(SPEED_DIAL).join("2.1_0"),
            r#"{"name": "Speed Dial", "chrome_url_overrides": {"newtab": "dial.html"}}"#,
        );
        manifest(
            &profile.join("Extensions").join(SPEED_DIAL).join("1.0_0"),
            r#"{"name": "Speed Dial", "chrome_url_overrides": {"newtab": "old.html"}}"#,
        );
        std::fs::write(
            profile.join("Preferences"),
            json!({"extensions": {"chrome_url_overrides": {"newtab": [
                {"entry": format!("chrome-extension://{SPEED_DIAL}/dial.html")},
                {"entry": format!("chrome-extension://{CADRAN}/app/app.html")},
            ]}}})
            .to_string(),
        )
        .expect("preferences");
        let reply = json!({"extensions": [
            {"id": SPEED_DIAL, "name": "speed Dial", "enabled": true, "version": "2.1", "path": null},
            {"id": CADRAN, "name": "Cadran", "enabled": true, "version": "1", "path": unpacked.to_string_lossy()},
            {"id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "name": "Off", "enabled": false, "version": "1"},
            {"name": "no id"},
        ]});
        let list = new_tab_candidates(&reply, Some(&profile));
        assert_eq!(
            list,
            vec![
                NewTabCandidate {
                    id: CADRAN.into(),
                    enabled: true,
                    new_tab_page: Some("app/app.html".into()),
                    new_tab_rank: Some(1.0),
                },
                NewTabCandidate {
                    id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
                    enabled: false,
                    new_tab_page: None,
                    new_tab_rank: None,
                },
                NewTabCandidate {
                    id: SPEED_DIAL.into(),
                    enabled: true,
                    new_tab_page: Some("dial.html".into()),
                    new_tab_rank: Some(0.0),
                },
            ]
        );
        assert_eq!(
            ardia_state::new_tab_extensions::chrome_new_tab_override(&list).as_deref(),
            Some("chrome-extension://imfeikbeimbfpmgfkkmjekabdehiiajc/dial.html")
        );
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn a_manifest_with_broken_locales_or_no_folder_has_no_override() {
        let profile = scratch("locales");
        let broken = profile.join("broken");
        manifest(
            &broken,
            r#"{"name": "__MSG_name__", "default_locale": "en", "chrome_url_overrides": {"newtab": "a.html"}}"#,
        );
        std::fs::create_dir_all(broken.join("_locales").join("en")).expect("locale");
        std::fs::write(
            broken.join("_locales").join("en").join("messages.json"),
            r#"{"name": "not an entry"}"#,
        )
        .expect("messages");
        let reply = json!([
            {"id": CADRAN, "name": "a", "enabled": true, "path": broken.to_string_lossy()},
            {"id": SPEED_DIAL, "name": "b", "enabled": true, "version": "9"},
            {"id": "../../etc", "name": "c", "enabled": true, "version": "1"},
        ]);
        let list = new_tab_candidates(&reply, Some(&profile));
        assert!(
            list.iter().all(|ext| ext.new_tab_page.is_none()),
            "{list:?}"
        );
        assert_eq!(new_tab_candidates(&reply, None).len(), 3);
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn hostile_manifest_values_never_open_outside_their_extension() {
        let profile = scratch("hostile");
        let prefix = format!("chrome-extension://{CADRAN}/");
        for (n, value) in crate::control_ops::tests::shared_hostile_values()
            .into_iter()
            .enumerate()
        {
            let folder = profile.join(format!("x{n}"));
            std::fs::create_dir_all(&folder).expect("folder");
            std::fs::write(
                folder.join("manifest.json"),
                json!({"name": "x", "chrome_url_overrides": {"newtab": value}}).to_string(),
            )
            .expect("manifest");
            let reply = json!([{"id": CADRAN, "name": "x", "enabled": true, "path": folder.to_string_lossy()}]);
            let list = new_tab_candidates(&reply, Some(&profile));
            let opened = ardia_state::new_tab_extensions::chrome_new_tab_override(&list);
            if let Some(url) = opened {
                assert!(url.starts_with(&prefix), "{value} -> {url}");
                let parsed = url::Url::parse(&url).expect("parses");
                assert_eq!(parsed.host_str(), Some(CADRAN), "{value} -> {url}");
                assert!(
                    !url.chars()
                        .any(|c| c.is_whitespace() || c.is_control() || c == '\\'),
                    "{value} -> {url}"
                );
            }
        }
        let folder = profile.join("control");
        manifest(
            &folder,
            r#"{"chrome_url_overrides": {"newtab": "dial.html"}}"#,
        );
        let reply =
            json!([{"id": CADRAN, "name": "x", "enabled": true, "path": folder.to_string_lossy()}]);
        assert_eq!(
            ardia_state::new_tab_extensions::chrome_new_tab_override(&new_tab_candidates(
                &reply,
                Some(&profile)
            )),
            Some(format!("{prefix}dial.html")),
            "the positive control opens"
        );
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn a_new_window_takes_the_profile_the_reducer_would() {
        let state = BrowserState::default();
        let missing = ProfileId::new("missing");
        assert_eq!(
            home_window_profile(&state, Some(missing)),
            state.last_active_profile()
        );
    }

    #[test]
    fn desktop_about_blank_over_new_tab_consumes_without_document_counter() {
        use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine};
        use ardia_state::BrowserStore;
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        use ardia_state::tabs::BLANK_ADDRESS;

        let _scope = crate::control_scope::ControlScope::isolated();
        for base in [HomeOverNewTab::Pending, HomeOverNewTab::Committed(1)] {
            let session = SessionData::fresh(LoadOptions::default());
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(session, 1_795_000_000_000),
                IdGen::with_launch("ntpblank"),
            ));
            let mock = Arc::new(MockBrowserEngine::started());
            let engine: Arc<dyn BrowserEngine> = mock.clone();
            let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
            app.start();
            app.pump();
            let window = app.focused_window().unwrap();
            let tab = app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .unwrap()
                .id
                .clone();
            let engine_tab = app.engine_tab(&tab).unwrap();
            mock.load_url(engine_tab, "chrome://newtab/", false)
                .unwrap();
            app.pump();
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    url: Some(BLANK_ADDRESS.into()),
                    can_go_back: Some(false),
                    can_go_forward: Some(false),
                    loading: Some(true),
                    new_tab_home: Some(Some(NewTabHome::Opening)),
                    ..Default::default()
                },
            });
            app.bridge.lock().set_home_over_new_tab(&tab, Some(base));
            mock.push_same_document(engine_tab, BLANK_ADDRESS).unwrap();
            let info = mock.tab_info(engine_tab).unwrap();
            assert_eq!(info.committed_document_count, 1);
            assert_eq!(info.committed_origin, None);
            mock.emit(EngineEvent::LoadingChanged {
                tab: engine_tab,
                loading: false,
            });
            app.pump();
            let listed = app.store().snapshot().tabs[&tab].clone();
            assert_eq!(listed.url, BLANK_ADDRESS);
            assert!(listed.live.can_go_back);
            assert_eq!(listed.live.new_tab_home, Some(NewTabHome::Committed));
        }
    }

    #[test]
    fn pending_new_tab_placeholder_race_preserves_custom_home_in_same_or_split_drains() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::BrowserStore;
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};

        let _scope = crate::control_scope::ControlScope::isolated();
        let home = "https://home.example/";
        for split_drain in [false, true] {
            let session = SessionData::fresh(LoadOptions::default());
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(session, 1_795_000_000_000),
                IdGen::with_launch("ntprace"),
            ));
            let mock = Arc::new(MockBrowserEngine::started());
            let engine: Arc<dyn BrowserEngine> = mock.clone();
            let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
            app.start();
            app.pump();
            let window = app.focused_window().unwrap();
            let tab = app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .unwrap()
                .id
                .clone();
            let engine_tab = app.engine_tab(&tab).unwrap();
            mock.set_pending_page(engine_tab, "chrome://newtab/", true)
                .unwrap();
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    url: Some(home.into()),
                    can_go_back: Some(false),
                    can_go_forward: Some(false),
                    loading: Some(true),
                    new_tab_home: Some(Some(NewTabHome::Opening)),
                    ..Default::default()
                },
            });
            app.bridge
                .lock()
                .set_home_over_new_tab(&tab, Some(HomeOverNewTab::Pending));
            mock.load_url(engine_tab, "chrome://newtab/", false)
                .unwrap();
            if split_drain {
                app.pump();
                assert_eq!(
                    app.store().snapshot().tabs[&tab].live.new_tab_home,
                    Some(NewTabHome::Opening)
                );
            }
            mock.load_url(engine_tab, home, false).unwrap();
            app.pump();
            let listed = app.store().snapshot().tabs[&tab].clone();
            assert_eq!(listed.url, home);
            assert!(listed.live.can_go_back);
            assert_eq!(listed.live.new_tab_home, Some(NewTabHome::Committed));
            assert_eq!(
                app.bridge.lock().runtime(&tab).engine.home.over_new_tab,
                None
            );
        }
    }
}
