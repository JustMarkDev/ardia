use ardia_engine::{EngineEvent, EngineTabId, TabInfo};
use ardia_state::TabId;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::new_tab_home::NewTabHome;

use super::{PageBatch, is_blank_link, is_extension_page, same_extension};
use crate::coordinator::{AppCoordinator, HomeDocument};
use crate::new_tab_pages::{home_after_document_commit, stale_home_placeholder};
use crate::tab_offers::is_chromium_new_tab_page;

pub(super) fn committed_address(info: &TabInfo) -> &str {
    if info.committed_url.is_empty() {
        &info.url
    } else {
        &info.committed_url
    }
}

pub(super) fn has_committed_home_document(tab: &ardia_state::tabs::Tab, info: &TabInfo) -> bool {
    !info.committed_url.is_empty() && !stale_home_placeholder(tab, &info.committed_url)
}

impl AppCoordinator {
    pub(super) fn reconcile_home_page_update(&self, tab: &TabId, update: &mut PageUpdate) {
        if update.new_tab_home.is_some() {
            return;
        }
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(stage @ (NewTabHome::Opening | NewTabHome::Committed)) = listed.live.new_tab_home
        else {
            return;
        };
        let info = self.engine_tab(tab).and_then(|engine_tab| {
            self.engine()
                .and_then(|engine| engine.tab_info(engine_tab).ok())
                .map(|info| (engine_tab, info))
        });
        if stage == NewTabHome::Committed
            && info
                .as_ref()
                .is_some_and(|(engine_tab, _)| self.home_history_moved(tab, *engine_tab))
        {
            {
                let mut bridge = self.bridge.lock();
                bridge.set_home_document(tab, None);
                bridge.set_home_over_new_tab(tab, None);
            }
            update.new_tab_home = Some(None);
            return;
        }
        let has_committed = info
            .as_ref()
            .is_some_and(|(_, info)| has_committed_home_document(listed, info));
        let history_changed = update
            .can_go_back
            .is_some_and(|v| v != listed.live.can_go_back)
            || update
                .can_go_forward
                .is_some_and(|v| v != listed.live.can_go_forward);
        if history_changed {
            if !listed.live.can_go_back
                && update.can_go_back == Some(true)
                && update.can_go_forward != Some(true)
                && let Some((engine_tab, _)) = &info
                && self.consume_home_over_new_tab(tab, *engine_tab)
            {
                let promoted = stage == NewTabHome::Opening
                    && update.loading == Some(false)
                    && has_committed
                    && (update.url.is_some() || listed.live.navigation.is_none());
                update.new_tab_home = Some(Some(if promoted {
                    NewTabHome::Committed
                } else {
                    stage
                }));
            }
            return;
        }
        if stage == NewTabHome::Opening && update.loading == Some(false) && !has_committed {
            update.new_tab_home = Some(Some(NewTabHome::Opening));
        }
    }

    pub(super) fn settled_on_engine_new_tab(
        &self,
        event: &EngineEvent,
        batch: &mut PageBatch,
    ) -> bool {
        let Some(engine_tab) = event.tab() else {
            return false;
        };
        let Some(tab) = self.state_tab(engine_tab) else {
            return false;
        };
        let (on_new_tab, consumed) = {
            let bridge = self.bridge.lock();
            let runtime = bridge.runtime(&tab);
            (runtime.engine.new_tab, runtime.consumed_auto_home)
        };
        let tab_info = || {
            self.engine()
                .and_then(|engine| engine.tab_info(engine_tab).ok())
                .unwrap_or_default()
        };
        match event {
            EngineEvent::UrlChanged { url, .. }
                if is_blank_link(url)
                    && self.store.read(|state| {
                        state.tab(tab.as_str()).is_some_and(|t| {
                            stale_home_placeholder(t, url)
                                || (consumed
                                    && (url.is_empty()
                                        || t.live.navigation.as_deref().unwrap_or(&t.url)
                                            != ardia_state::tabs::BLANK_ADDRESS))
                        })
                    }) =>
            {
                true
            }
            EngineEvent::UrlChanged { url, .. } if is_chromium_new_tab_page(url) => {
                self.flush_pages(batch);
                self.arrive_on_engine_new_tab(&tab, engine_tab, &tab_info(), NewTabHome::Opening);
                true
            }
            EngineEvent::UrlChanged { .. } if on_new_tab || consumed => {
                if let Some((listed, update)) = self.page_update_for(event, batch) {
                    batch.add(listed, update, false);
                }
                self.flush_pages(batch);
                self.bridge.lock().leave_engine_new_tab(&tab);
                true
            }
            EngineEvent::DocumentCommitted { .. } => {
                self.flush_pages(batch);
                let state = self.store.snapshot();
                if state.tab(tab.as_str()).is_some_and(|listed| {
                    let target = listed.live.navigation.as_deref().unwrap_or(&listed.url);
                    match ardia_ui::InternalPage::of(target) {
                        Some(ardia_ui::InternalPage::NewTab) => {
                            !self.shows_engine_new_tab(&tab)
                                && matches!(
                                    listed.live.new_tab_home,
                                    Some(NewTabHome::Opening | NewTabHome::Committed)
                                )
                        }
                        Some(_) => true,
                        None => false,
                    }
                }) {
                    return false;
                }
                let info = tab_info();
                if let Some(listed) = state.tab(tab.as_str()) {
                    if listed.live.new_tab_home == Some(NewTabHome::Committed)
                        && self.same_home_document(&tab, info.committed_document_count)
                    {
                        return false;
                    }
                    if let Some(home) = home_after_document_commit(listed, committed_address(&info))
                    {
                        let history_index = (home == Some(NewTabHome::Committed))
                            .then(|| self.current_home_history_index(engine_tab))
                            .flatten();
                        {
                            let mut bridge = self.bridge.lock();
                            bridge.set_home_document(
                                &tab,
                                (home == Some(NewTabHome::Committed)).then_some(HomeDocument {
                                    count: info.committed_document_count,
                                    history_index,
                                }),
                            );
                            if home.is_none() {
                                bridge.set_home_over_new_tab(&tab, None);
                            }
                        }
                        self.dispatch_quietly(Action::UpdatePage {
                            tab: tab.clone(),
                            update: PageUpdate {
                                new_tab_home: Some(home),
                                ..Default::default()
                            },
                        });
                        if home.is_none() && is_chromium_new_tab_page(&info.url) {
                            self.land_on_engine_new_tab(&tab, engine_tab, &info, None);
                        }
                    } else if is_chromium_new_tab_page(&info.url) {
                        self.arrive_on_engine_new_tab(
                            &tab,
                            engine_tab,
                            &info,
                            NewTabHome::Committed,
                        );
                    }
                } else if is_chromium_new_tab_page(&info.url) {
                    self.arrive_on_engine_new_tab(&tab, engine_tab, &info, NewTabHome::Committed);
                }
                false
            }
            EngineEvent::ShownTitleChanged { url, .. } => {
                on_new_tab || is_chromium_new_tab_page(url)
            }
            EngineEvent::TitleChanged { .. }
            | EngineEvent::FaviconChanged { .. }
            | EngineEvent::ThemeColorChanged { .. }
            | EngineEvent::LoadingChanged { .. }
            | EngineEvent::ProgressChanged { .. } => on_new_tab,
            _ => false,
        }
    }

    pub(super) fn arrive_on_engine_new_tab(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        info: &TabInfo,
        extension_stage: NewTabHome,
    ) {
        if !is_chromium_new_tab_page(&info.url) {
            return;
        }
        let (on_new_tab, pending_auto_home) = {
            let mut bridge = self.bridge.lock();
            if bridge.pending_openings.contains_key(tab) || bridge.runtime(tab).consumed_auto_home {
                bridge.runtime_mut(tab).engine.new_tab = true;
                return;
            }
            let runtime = bridge.runtime(tab);
            (
                runtime.engine.new_tab,
                runtime.engine.home.pending_auto_home,
            )
        };
        if on_new_tab
            && self.store.read(|s| {
                s.tab(tab.as_str())
                    .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::WaitingForExtension))
            })
        {
            self.prune_expired_new_tab_waiters();
        }
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if stale_home_placeholder(listed, &info.url)
            || (!on_new_tab
                && matches!(
                    listed.live.new_tab_home,
                    Some(NewTabHome::Opening | NewTabHome::Committed)
                )
                && ardia_ui::InternalPage::of(
                    listed.live.navigation.as_deref().unwrap_or(&listed.url),
                )
                .is_some())
        {
            return;
        }
        let fresh = !on_new_tab && crate::new_tab_pages::shows_bare_new_tab(listed);
        let automatic = fresh
            || (on_new_tab
                && (listed.live.new_tab_home == Some(NewTabHome::WaitingForExtension)
                    || pending_auto_home));
        self.land_on_engine_new_tab(tab, engine_tab, info, automatic.then_some(extension_stage));
        if fresh && self.bridge.lock().runtime(tab).engine.new_tab {
            self.bridge
                .lock()
                .runtime_mut(tab)
                .engine
                .home
                .pending_auto_home = true;
            let target = tab.clone();
            self.post(move |app| app.open_pending_new_tab_home(&target, engine_tab));
        }
    }

    pub(super) fn land_on_engine_new_tab(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        info: &TabInfo,
        home: Option<NewTabHome>,
    ) {
        let other_page = self
            .internal_page_of(tab)
            .is_some_and(|page| page != ardia_ui::InternalPage::NewTab);
        if other_page {
            return;
        }
        if is_extension_page(&info.committed_url) {
            let state = self.store.snapshot();
            let Some(listed) = state.tab(tab.as_str()) else {
                return;
            };
            let moved = listed.url != info.committed_url;
            let history_index = (home == Some(NewTabHome::Committed))
                .then(|| self.current_home_history_index(engine_tab))
                .flatten();
            {
                let mut bridge = self.bridge.lock();
                bridge.leave_engine_new_tab(tab);
                if let Some(stage) = home {
                    bridge.set_home_document(
                        tab,
                        (stage == NewTabHome::Committed).then_some(HomeDocument {
                            count: info.committed_document_count,
                            history_index,
                        }),
                    );
                }
                if moved {
                    bridge.clear_tab_icon(tab);
                    bridge.take_theme_stale(tab);
                    drop(bridge);
                    self.clear_recorded_visit(tab);
                }
            }
            self.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    new_tab_home: home.map(Some),
                    url: Some(info.committed_url.clone()),
                    title: (!info.title.is_empty()).then(|| info.title.clone()),
                    loading: Some(info.loading),
                    progress: Some(info.progress as f32),
                    can_go_back: Some(info.can_go_back),
                    can_go_forward: Some(info.can_go_forward),
                    favicon: moved.then_some(None),
                    icon_theme: moved.then_some(None),
                    theme_color: moved.then_some(None),
                    ..PageUpdate::default()
                },
            });
            let own_icon = info
                .favicon_url
                .clone()
                .filter(|icon| same_extension(icon, &info.committed_url));
            if moved && own_icon.is_some() {
                self.favicon_for_tab(tab.clone(), own_icon);
            }
            return;
        }
        let Some(blank) = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|listed| listed.url.is_empty())
        else {
            return;
        };
        {
            let mut bridge = self.bridge.lock();
            let page = &mut bridge.runtime_mut(tab).engine;
            page.new_tab = true;
            page.theme_stale = false;
            bridge.clear_tab_icon(tab);
        }
        self.clear_recorded_visit(tab);
        let page = ardia_ui::InternalPage::NewTab;
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: (!blank).then(|| page.url()),
                title: Some(if blank {
                    String::new()
                } else {
                    page.title().to_owned()
                }),
                favicon: Some(None),
                loading: Some(false),
                progress: Some(0.0),
                can_go_back: Some(info.can_go_back),
                can_go_forward: Some(info.can_go_forward),
                theme_color: Some(None),
                icon_theme: Some(None),
                ..PageUpdate::default()
            },
        });
    }
}
