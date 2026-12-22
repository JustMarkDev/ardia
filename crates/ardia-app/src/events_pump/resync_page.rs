use ardia_engine::{EngineTabId, TabInfo};
use ardia_state::TabId;
use ardia_state::actions::{Action, PageUpdate};

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn resync_page_chrome(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        devtools: bool,
        fullscreen: Option<bool>,
    ) {
        self.resync_devtools(tab, engine_tab, devtools);
        self.resync_fullscreen(tab, fullscreen);
    }

    fn resync_devtools(&self, tab: &TabId, engine_tab: EngineTabId, open: bool) {
        if self.devtools_open(tab) == open {
            return;
        }
        self.devtools_moved(tab, engine_tab, open);
    }

    pub(super) fn devtools_moved(&self, tab: &TabId, engine_tab: EngineTabId, open: bool) {
        let window = self.window_of(tab);
        self.devtools_changed(tab, open);
        self.forget_devtools_view(engine_tab);
        if let Some(window) = window {
            self.touch(window);
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
    }

    fn resync_fullscreen(&self, tab: &TabId, fullscreen: Option<bool>) {
        let Some(fullscreen) = fullscreen else {
            return;
        };
        let stale = self.store.read(|state| {
            state
                .tab(tab.as_str())
                .is_some_and(|listed| listed.live.fullscreen != fullscreen)
        });
        if !stale {
            return;
        }
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                fullscreen: Some(fullscreen),
                ..PageUpdate::default()
            },
        });
        if let Some(engine) = self.engine() {
            self.apply_auto_pip_for(&self.store().snapshot(), &engine);
        }
        if let Some(window) = self.window_of(tab) {
            self.touch(window);
        }
    }

    pub(super) fn resync_icon_left_behind(
        &self,
        tab: &TabId,
        info: &TabInfo,
        update: &mut PageUpdate,
    ) {
        if !info.discarded {
            self.forget_icon_left_behind(tab, &info.url, update);
        }
    }

    pub(super) fn resync_icon(&self, tab: &TabId, info: &TabInfo) {
        if info.discarded || super::favicon_site_changed(&info.committed_url, &info.url) {
            return;
        }
        let engine_icon = info.favicon_url.as_deref();
        let Some(engine_icon) = engine_icon.filter(|url| !url.trim().is_empty()) else {
            return;
        };
        let shown = self
            .bridge
            .lock()
            .tab_icons
            .get(tab)
            .and_then(|icon| icon.url.clone());
        if shown.as_deref() != Some(engine_icon) {
            self.favicon_for_tab(tab.clone(), Some(engine_icon.to_owned()));
        }
    }
}
