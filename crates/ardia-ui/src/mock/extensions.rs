use super::*;

impl MockUiHost {
    pub fn set_extension_install(&self, window: WindowId, install: ExtensionInstallView) {
        self.recorded.lock().installs.insert(window, install);
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub fn set_extensions(&self, items: Vec<ExtensionItem>) {
        self.recorded.lock().extensions = items;
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub fn set_extension_new_tab_page(&self, page: Option<String>) {
        self.recorded.lock().extension_new_tab_page = page;
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub fn open_extension_new_tab_page_in(&self, tab: TabId) {
        let mut recorded = self.recorded.lock();
        if let Some(page) = recorded.extension_new_tab_page.clone() {
            recorded.extension_new_tab_tabs.insert(tab, page);
        }
        drop(recorded);
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub fn set_extension_popup(&self, window: WindowId, popup: Option<ExtensionPopupView>) {
        {
            let mut recorded = self.recorded.lock();
            match popup {
                Some(popup) => recorded.popups.insert(
                    window,
                    (
                        popup.extension_id,
                        popup.name,
                        popup.view.map_or(0, |view| view.as_ptr() as usize),
                        popup.size,
                        popup.content_scale,
                        popup.sized,
                    ),
                ),
                None => recorded.popups.remove(&window),
            };
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub fn set_side_panel(&self, window: WindowId, panel: Option<crate::host_data::SidePanelView>) {
        {
            let mut recorded = self.recorded.lock();
            match panel {
                Some(panel) => recorded.side_panels.insert(
                    window,
                    (
                        panel.extension_id,
                        panel.title,
                        panel.icon,
                        panel.view.map_or(0, |view| view.as_ptr() as usize),
                        panel.opened,
                    ),
                ),
                None => recorded.side_panels.remove(&window),
            };
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }
}
