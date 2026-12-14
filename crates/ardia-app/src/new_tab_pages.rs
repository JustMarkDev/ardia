use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::actions::Action;
use ardia_state::new_tab_extensions::{
    NewTabCandidate, NewTabChoice, NewTabExtensions, NewTabPlace, NewTabVia, OverridableTabs,
    is_extension_id, new_tab_override_ranks, new_tab_place, same_page_address,
};
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, TabId, WindowId};
use futures::channel::oneshot;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::counted::Token;

const MAX_PREFERENCES_BYTES: u64 = 64 * 1024 * 1024;

pub struct LateHome {
    tab: TabId,
    profile: ProfileId,
    consent: Token,
}

#[derive(Default)]
pub struct NewTabPages {
    book: NewTabExtensions<LateHome>,
    overridable: OverridableTabs<TabId>,
    override_tabs: HashMap<TabId, String>,
}

impl NewTabPages {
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
    }

    #[cfg(test)]
    pub(crate) fn override_tab_count(&self) -> usize {
        self.override_tabs.len()
    }

    pub fn has_waiter(&self, profile: &ProfileId) -> bool {
        self.book.has_waiter(profile)
    }

    pub fn forget_profile(&mut self, profile: &ProfileId) {
        self.book.forget_profile(profile);
    }

    pub(crate) fn forget_extension_list(&mut self, profile: &ProfileId) {
        self.book.forget_list(profile);
    }

    #[cfg(test)]
    pub(crate) fn set_list(&mut self, profile: ProfileId, list: Vec<NewTabCandidate>, now: i64) {
        let _ = self.book.set_list(profile, list, now);
    }
}

fn store_folder(profile_dir: &Path, id: &str, version: Option<&str>) -> Option<PathBuf> {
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

pub(crate) fn shows_bare_new_tab(tab: &ardia_state::tabs::Tab) -> bool {
    ardia_state::tabs::is_new_tab_url(&tab.url)
        && tab.live.navigation.is_none()
        && tab.page.pending_restore().is_none()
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
                    && let (Some(window), Some(tab)) = (outcome.window, outcome.tab)
                {
                    self.settle_new_tab_page(&window, &tab);
                }
            }
            Err(problem) => log::debug!("OpenWindow changed nothing: {problem}"),
        }
    }

    pub(crate) fn note_new_tab_page_opened(&self, tab: &TabId, choice: &NewTabChoice) {
        self.bridge.lock().new_tab_pages.note_opened(tab, choice);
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

    pub(crate) fn settle_new_tab_page(&self, window: &WindowId, tab: &TabId) {
        let state = self.store().snapshot();
        let Some(waited) = state.tab(tab.as_str()).map(|t| t.profile_id.clone()) else {
            return;
        };
        let place = new_tab_place(&state, Some(window.as_str()), Some(&waited));
        let late = LateHome {
            tab: tab.clone(),
            profile: waited.clone(),
            consent: crate::counted::token(),
        };
        let now = ardia_state::store::now_ms();
        let ready = {
            let mut bridge = self.bridge.lock();
            let pages = &mut bridge.new_tab_pages;
            pages.overridable.watch(tab.clone());
            pages.book.when_listed(place.as_ref(), late, now)
        };
        match ready {
            Some(late) => self.open_late_new_tab_page(late),
            None => {
                let _ = self.resolve_profile(&waited);
                self.fetch_extensions(&waited);
            }
        }
    }

    pub(crate) fn open_new_tab_home_in(&self, tab: &TabId) {
        let state = self.store().snapshot();
        let Some(listed) = state
            .tab(tab.as_str())
            .filter(|listed| shows_bare_new_tab(listed))
        else {
            return;
        };
        let window = listed.window_id.clone();
        let place = new_tab_place(&state, Some(window.as_str()), Some(&listed.profile_id));
        let choice = self.choose_new_tab_page(&state, place.as_ref());
        let Some(url) = choice.url.clone() else {
            if choice.waits {
                self.settle_new_tab_page(&window, tab);
            }
            return;
        };
        let navigated = self.dispatch_action(Action::Navigate {
            tab: tab.clone(),
            input: url,
        });
        match navigated {
            Ok(_) => self.note_new_tab_page_opened(tab, &choice),
            Err(problem) => log::debug!("{tab} didn't open its New Tab page: {problem}"),
        }
    }

    pub(crate) fn cancel_late_new_tab_page(&self, tab: &TabId) {
        self.bridge.lock().new_tab_pages.overridable.cancel(tab);
    }

    pub(crate) fn read_new_tab_list(
        &self,
        profile: &ProfileId,
        listed: Option<Value>,
        profile_dir: String,
        request: Arc<()>,
    ) {
        let expected_folder =
            crate::reconcile::canonical_profile_folder(&self.store().snapshot(), profile);
        let expected_gen = self.bridge.lock().profile_generation(profile);
        let me = self.weak();
        let profile = profile.clone();
        self.spawn(async move {
            let list = read_new_tab_candidates(listed, profile_dir).await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let current_state = me.store().snapshot();
            if !current_state.profiles.contains_key(&profile)
                || crate::reconcile::canonical_profile_folder(&current_state, &profile)
                    != expected_folder
                || me.bridge.lock().profile_generation(&profile) != expected_gen
            {
                return;
            }
            me.new_tab_list_arrived(profile, list, &request);
        });
    }

    fn new_tab_list_arrived(
        &self,
        profile: ProfileId,
        list: Option<Vec<NewTabCandidate>>,
        request: &Arc<()>,
    ) {
        let now = ardia_state::store::now_ms();
        let due = {
            let mut bridge = self.bridge.lock();
            if !bridge.finish_extension_load(&profile, request) {
                return;
            }
            let Some(list) = list else {
                return;
            };
            bridge.new_tab_pages.book.set_list(profile, list, now)
        };
        for late in due {
            self.open_late_new_tab_page(late);
        }
    }

    fn open_late_new_tab_page(&self, late: LateHome) {
        if !self
            .bridge
            .lock()
            .new_tab_pages
            .overridable
            .cancel(&late.tab)
        {
            return;
        }
        let state = self.store().snapshot();
        let Some(tab) = state.tab(late.tab.as_str()) else {
            return;
        };
        let bar_open = state
            .window(tab.window_id.as_str())
            .is_some_and(|w| w.chrome.command_bar.open);
        if tab.profile_id != late.profile
            || !shows_bare_new_tab(tab)
            || crate::control_decide::typed_opening_waits(&late.tab)
            || bar_open
        {
            return;
        }
        let place = new_tab_place(&state, Some(tab.window_id.as_str()), Some(&late.profile));
        let choice = self
            .bridge
            .lock()
            .new_tab_pages
            .book
            .choice(&state.settings, place.as_ref());
        let Some(url) = choice
            .url
            .clone()
            .filter(|url| !crate::control_decide::is_gated_url(url))
        else {
            return;
        };
        if let Some(via) = choice.via {
            ardia_telemetry::counts::add_for(late.consent.as_ref(), via.count_field(), 1);
        }
        let navigated = crate::control_decide::passing_gate(|| {
            self.dispatch_action(Action::Navigate {
                tab: late.tab.clone(),
                input: url,
            })
        });
        match navigated {
            Ok(_) => self.note_new_tab_page_opened(&late.tab, &choice),
            Err(problem) => log::debug!("{} didn't open its New Tab page: {problem}", late.tab),
        }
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
}
