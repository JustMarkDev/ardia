use super::{CommandPanel, HostsCache, IndexCache, IndexKey, IndexedState};
use super::{OpenTabRow, PanelKey};
use ardia_profile::expect::{self, Kind};
use ardia_profile::gate::{Gate, Held, hold};
use ardia_state::history::History;
use ardia_state::{BrowserState, TabId, WindowId};
use std::sync::{Arc, OnceLock};

pub(crate) struct IndexReady;

impl gpui::EventEmitter<IndexReady> for super::TextInput {}

#[derive(Default)]
pub(super) struct PendingIndex {
    keys: Vec<PanelKey>,
    held: Option<Held>,
    submit: SubmitWait,
    pub selection: Option<usize>,
    pub keyword: Option<ardia_state::omnibox::site_search::KeywordBySpace>,
}

#[derive(Debug, Default)]
pub(super) struct SubmitWait(Option<u64>);

impl SubmitWait {
    pub(super) fn settled(&mut self) {
        self.0 = None;
    }
}

impl Clone for SubmitWait {
    fn clone(&self) -> Self {
        SubmitWait(None)
    }
}

impl PartialEq for SubmitWait {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for SubmitWait {}

impl Drop for SubmitWait {
    fn drop(&mut self) {
        if let Some(window) = self.0.take() {
            expect::cancel_window(Kind::SubmitNavigate, window);
        }
    }
}

const BACKGROUND_ROWS: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Build {
    #[default]
    NotStarted,
    Warming,
    AwaitedByKeys,
}

impl Build {
    fn start(&mut self, awaited: bool) -> Option<gpui::Priority> {
        let (wanted, priority) = if awaited {
            (Build::AwaitedByKeys, gpui::Priority::High)
        } else {
            (Build::Warming, gpui::Priority::Low)
        };
        (*self < wanted).then(|| {
            *self = wanted;
            priority
        })
    }
}

pub(super) fn tab_rows<'a>(
    state: &'a BrowserState,
    profile: &'a ardia_state::ProfileId,
) -> impl Iterator<Item = OpenTabRow<'a>> {
    state
        .tabs
        .values()
        .filter(move |tab| &tab.profile_id == profile && !tab.live.peek)
        .map(|tab| OpenTabRow {
            id: &tab.id,
            url: &tab.url,
            title: &tab.title,
            custom_title: tab.custom_title.as_deref(),
            favicon: tab.favicon.as_deref(),
        })
}

impl IndexCache {
    fn refresh_history(&mut self, current: &Arc<History>) -> bool {
        let Some(delta) = self
            .key
            .history
            .as_ref()
            .and_then(|seen| current.changed_since(seen))
        else {
            return false;
        };
        let Some(data) = Arc::get_mut(&mut self.data).and_then(OnceLock::get_mut) else {
            return false;
        };
        let Some(index) = Arc::get_mut(&mut data.index) else {
            return false;
        };
        for url in delta.removed {
            if index.evict_history_row(url).is_none() {
                return false;
            }
        }
        let rows: Vec<_> = delta.changed.into_iter().map(|entry| entry.row()).collect();
        if index.refresh_history_rows(&rows).is_none() {
            return false;
        }
        self.key.history = Some(Arc::clone(current));
        true
    }
}

impl IndexedState {
    fn build(state: &BrowserState, profile: &ardia_state::ProfileId) -> Self {
        Self {
            index: Arc::new(state.suggestion_index(profile)),
        }
    }
}

impl CommandPanel {
    pub(super) fn profile_of(state: &BrowserState, window: &WindowId) -> ardia_state::ProfileId {
        state
            .window(window.as_str())
            .map(|w| w.profile_id.clone())
            .unwrap_or_else(|| state.last_active_profile())
    }

    pub(super) fn shown_tab<'a>(state: &'a BrowserState, window: &WindowId) -> Option<&'a TabId> {
        state.shown_page(window.as_str()).map(|t| &t.id)
    }

    pub(crate) fn forget_origin_unless_shown(&mut self, state: &BrowserState, window: &WindowId) {
        if self
            .came_from
            .as_ref()
            .is_some_and(|origin| !origin_holds(origin, state, window))
        {
            self.came_from = None;
        }
    }

    pub(super) fn switch_exempt<'a>(
        came_from: &'a Option<super::CommandTOrigin>,
        state: &'a BrowserState,
        window: &WindowId,
    ) -> Option<&'a TabId> {
        match came_from {
            Some(origin) if origin_holds(origin, state, window) => Some(&origin.from),
            _ => Self::shown_tab(state, window),
        }
    }

    pub(super) fn tab_hosts(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
    ) -> Arc<std::collections::HashSet<String>> {
        let profile = Self::profile_of(state, window);
        if let Some(cached) = &self.hosts
            && cached.profile == profile
            && std::ptr::eq(cached.tabs.as_ptr(), Arc::as_ptr(&state.tabs))
        {
            return Arc::clone(&cached.hosts);
        }
        let hosts = Arc::new(
            state
                .tabs
                .values()
                .filter(|tab| tab.profile_id == profile && !tab.url.is_empty())
                .map(|tab| ardia_state::omnibox::url::host_of(&tab.url))
                .filter(|host| !host.is_empty())
                .collect(),
        );
        self.hosts = Some(HostsCache {
            tabs: Arc::downgrade(&state.tabs),
            profile,
            hosts: Arc::clone(&hosts),
        });
        hosts
    }

    fn prepare_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
    ) -> (&mut IndexCache, Option<IndexCache>) {
        let profile = Self::profile_of(state, window);
        let data_store = state.engine_profile(&profile);
        let history = state.suggestion_history(&profile);
        let bookmarks = state.suggestion_bookmarks(&profile);
        let redirects =
            (!state.suggestion_redirects(&profile).is_empty()).then_some(&state.typed_redirects);
        let stale = self.index.take_if(|cached| {
            let same_inputs = cached
                .key
                .same_inputs(&profile, &data_store, bookmarks, redirects);
            if same_inputs
                && cached.key.history.as_ref().map(Arc::as_ptr) == history.map(Arc::as_ptr)
            {
                return false;
            }
            if cached.key.profile != profile || cached.key.data_store != data_store {
                self.pending_index = None;
            }
            self.session.invalidate();
            !same_inputs || !history.is_some_and(|current| cached.refresh_history(current))
        });
        let cache = self.index.get_or_insert_with(|| IndexCache {
            key: IndexKey::of(profile, data_store, history, bookmarks, redirects),
            data: Arc::default(),
            build: Build::default(),
        });
        (cache, stale)
    }

    pub(crate) fn warm_active_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &gpui::App,
    ) {
        if self.open || state.focus_order.first() == Some(window) {
            self.warm_index(state, window, cx);
        }
    }

    pub(crate) fn warm_index(&mut self, state: &BrowserState, window: &WindowId, cx: &gpui::App) {
        static PREWARM: std::sync::Once = std::sync::Once::new();
        PREWARM.call_once(|| {
            cx.background_executor()
                .spawn_with_priority(gpui::Priority::Low, async {
                    let _ = super::Bangs::bundled();
                })
                .detach();
        });
        if let Some(indexed) = self.indexed(state, window, false, cx)
            && self.open
        {
            let profile = Self::profile_of(state, window);
            self.session.prepare(
                &indexed.index,
                &state.tabs,
                tab_rows(state, &profile),
                Self::switch_exempt(&self.came_from, state, window),
            );
        }
    }

    pub(super) fn prepare_suggestions(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &gpui::App,
    ) -> Option<IndexedState> {
        self.indexed(state, window, true, cx)
    }

    fn indexed(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        small_now: bool,
        cx: &gpui::App,
    ) -> Option<IndexedState> {
        let input = self.input.downgrade();
        let (cache, old) = self.prepare_index(state, window);
        if let Some(old) = old {
            cx.background_executor()
                .spawn_with_priority(gpui::Priority::Low, async move { drop(old) })
                .detach();
        }
        if let Some(data) = cache.data.get() {
            return Some(data.clone());
        }
        let profile = cache.key.profile.clone();
        let rows = cache.key.history.as_ref().map_or(0, |h| h.len())
            + state.suggestion_bookmarks(&profile).map_or(0, |b| b.len());
        if small_now && rows < BACKGROUND_ROWS && cache.build == Build::NotStarted {
            return Some(
                cache
                    .data
                    .get_or_init(|| IndexedState::build(state, &profile))
                    .clone(),
            );
        }
        let priority = cache.build.start(small_now)?;
        let data = Arc::clone(&cache.data);
        let source = state.clone();
        let build = cx
            .background_executor()
            .spawn_with_priority(priority, async move {
                if Arc::strong_count(&data) > 1 && data.get().is_none() {
                    let _ = data.set(IndexedState::build(&source, &profile));
                }
            });
        cx.spawn(async move |cx| {
            build.await;
            let _ = input.update(cx, |_, cx| cx.emit(IndexReady));
        })
        .detach();
        None
    }

    pub(super) fn defer_rows(&mut self) {
        self.pending_index.get_or_insert_default();
        if self.shown_rows_key.is_none() {
            self.result = Default::default();
            self.set_selection(None);
            self.waiting_rows = None;
            self.completion.clear();
            self.offered = None;
        }
    }

    pub(crate) fn queue_key(&mut self, key: PanelKey) -> bool {
        let Some(pending) = &mut self.pending_index else {
            return false;
        };
        pending.keys.push(key);
        pending.held.get_or_insert_with(|| hold(Gate::OmniboxIndex));
        true
    }

    pub(crate) fn await_submit(&mut self, window: u64) {
        if let Some(pending) = self.pending_index.as_mut().filter(|p| !p.keys.is_empty()) {
            pending.submit.0 = Some(window);
        } else if let Some(provider) = &mut self.provider_enter {
            provider.submit.0 = Some(window);
        }
    }

    pub(crate) fn submit_waiting(&self) -> Option<expect::Stage> {
        if self.queued_keys() > 0 {
            Some(expect::Stage::Queued)
        } else {
            self.provider_enter
                .as_ref()
                .map(|_| expect::Stage::Provider)
        }
    }

    pub(crate) fn queued_keys(&self) -> usize {
        self.pending_index
            .as_ref()
            .map_or(0, |pending| pending.keys.len())
    }

    pub(crate) fn resume_index(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &mut gpui::App,
    ) -> Option<Vec<PanelKey>> {
        if !self.open || self.pending_index.is_none() {
            return None;
        }
        self.prepare_suggestions(state, window, cx)?;
        let pending = self.pending_index.as_mut()?;
        let keys = std::mem::take(&mut pending.keys);
        pending.held = None;
        pending.submit.settled();
        let selection = pending.selection;
        let now = ardia_state::store::now_ms();
        if pending.keyword.is_some() {
            self.refresh(state, window, self.prevent_inline, now, cx);
        } else {
            let _span = ardia_profile::span(ardia_profile::Span::OmniboxQuery);
            self.pending_index = None;
            self.rebuild_for_remote(state, window, now, cx);
        }
        if let Some(selection) = selection {
            self.select(selection, cx);
        }
        Some(keys)
    }

    pub(crate) fn waiting_for_keyword(&self) -> bool {
        self.pending_index
            .as_ref()
            .is_some_and(|p| p.keyword.is_some())
    }
}

fn origin_holds(origin: &super::CommandTOrigin, state: &BrowserState, window: &WindowId) -> bool {
    state
        .shown_page(window.as_str())
        .is_some_and(|shown| shown.id == origin.opened)
        && state.tab(origin.opened.as_str()).is_some_and(|opened| {
            opened.url.is_empty() || ardia_state::tabs::is_new_tab_url(&opened.url)
        })
}

#[cfg(test)]
mod build_tests {
    use super::*;

    #[test]
    fn a_build_keys_wait_for_never_stays_at_low_priority() {
        for code in 0..32u32 {
            let mut build = Build::default();
            let (mut warmed, mut awaited) = (false, false);
            for awaits in (0..5).map(|bit| code & (1 << bit) != 0) {
                let started = build.start(awaits);
                let expected = match awaits {
                    true if !awaited => Some(gpui::Priority::High),
                    false if !awaited && !warmed => Some(gpui::Priority::Low),
                    _ => None,
                };
                assert_eq!(started, expected, "{code:05b}");
                awaited |= awaits;
                warmed |= !awaits;
            }
        }
    }
}

#[cfg(test)]
mod submit_wait_tests {
    use super::*;
    use ardia_profile::expect::{Category, Surface};

    const ENTER: PanelKey = PanelKey::Enter {
        meta: false,
        alt: false,
        shift: false,
        ctrl: false,
    };

    fn queued_submit(panel: &mut CommandPanel, window: u64) {
        expect::expect(
            Kind::SubmitNavigate,
            Surface {
                category: Category::Private,
                window,
            },
        )
        .expect("the registry has room");
        panel.defer_rows();
        assert!(panel.queue_key(ENTER));
        panel.await_submit(window);
    }

    #[gpui::test]
    fn a_second_enter_while_a_provider_answers_keeps_the_first_submit_waiting(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let window = u64::MAX - 10;
            let mut panel = CommandPanel::new(cx);
            panel.scope = Some(ardia_state::omnibox::site_search::SearchScope {
                kind: ardia_state::omnibox::site_search::ScopeKind::Provider,
                name: "provider".into(),
                host: String::new(),
                url: String::new(),
                engine_id: None,
                provider_id: Some("provider".into()),
                custom_site_id: None,
                brand_color: None,
            });
            panel.typed = "query".into();
            let surface = Surface {
                category: Category::Main,
                window,
            };
            for _ in 0..2 {
                expect::expect(Kind::SubmitNavigate, surface).expect("the registry has room");
                assert!(panel.wait_for_provider_on_enter(super::super::Disposition::Current));
                assert_eq!(panel.submit_waiting(), Some(expect::Stage::Provider));
                panel.await_submit(window);
            }
            assert_eq!(
                expect::cancel_window(Kind::SubmitNavigate, window),
                1,
                "replacing the provider wait must not cancel the submit it carries"
            );
        });
    }

    #[gpui::test]
    fn dismissing_or_resetting_the_bar_cancels_the_submit_its_queue_held(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let mut panel = CommandPanel::new(cx);
            queued_submit(&mut panel, u64::MAX - 1);
            panel.close();
            assert_eq!(expect::cancel_window(Kind::SubmitNavigate, u64::MAX - 1), 0);

            queued_submit(&mut panel, u64::MAX - 2);
            panel.reset_bar();
            assert_eq!(expect::cancel_window(Kind::SubmitNavigate, u64::MAX - 2), 0);

            queued_submit(&mut panel, u64::MAX - 3);
            panel.pending_index = None;
            assert_eq!(expect::cancel_window(Kind::SubmitNavigate, u64::MAX - 3), 0);

            queued_submit(&mut panel, u64::MAX - 4);
            panel.pending_index.as_mut().unwrap().submit.0 = None;
            panel.close();
            assert_eq!(
                expect::cancel_window(Kind::SubmitNavigate, u64::MAX - 4),
                1,
                "a submit the index already replayed stays with the replay"
            );
        });
    }
}
