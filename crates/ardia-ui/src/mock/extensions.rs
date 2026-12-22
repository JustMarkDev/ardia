use super::*;

pub(super) type PopupRecord = (
    String,
    String,
    usize,
    (f32, f32),
    Option<f32>,
    bool,
    Option<crate::window::layout::Rect>,
);

impl MockUiHost {
    pub fn take_extension_anchor(&self) -> Option<crate::window::layout::Rect> {
        self.recorded.lock().last_extension_anchor.take()
    }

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

    pub(super) fn extension_popup_view(&self, window_id: &WindowId) -> Option<ExtensionPopupView> {
        let (extension_id, name, view, size, content_scale, sized, anchor) =
            self.recorded.lock().popups.get(window_id).cloned()?;
        Some(ExtensionPopupView {
            extension_id,
            anchor,
            name,
            view: (view != 0).then_some(NativeViewHandle(view as *mut c_void)),
            size,
            content_scale,
            sized,
        })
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
                        popup.anchor,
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
