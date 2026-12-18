use super::MockUiHost;

#[derive(Default)]
pub(super) struct Menus {
    pub(super) preview_popups: bool,
    pub(super) menu_pick: Option<Option<String>>,
    pub(super) held_menus: Option<Vec<futures::channel::oneshot::Sender<Option<String>>>>,
    pub(super) native_menu_open: bool,
}

impl MockUiHost {
    #[cfg(all(feature = "preview", target_os = "macos"))]
    pub fn enable_preview_popups(&self) {
        self.recorded.lock().menus.preview_popups = true;
    }

    pub fn set_menu_pick(&self, pick: Option<Option<String>>) {
        self.recorded.lock().menus.menu_pick = pick;
    }

    #[cfg(test)]
    pub(crate) fn set_arc_themes(&self, themes: Vec<crate::host::ArcThemeChoice>) {
        self.recorded.lock().arc_themes = themes;
    }

    pub fn hold_menus(&self) {
        self.recorded.lock().menus.held_menus = Some(Vec::new());
    }

    pub fn resolve_menu(&self, pick: Option<String>) -> bool {
        let sender = {
            let mut recorded = self.recorded.lock();
            let sender = recorded
                .menus
                .held_menus
                .as_mut()
                .and_then(|held| (!held.is_empty()).then(|| held.remove(0)));
            if recorded
                .menus
                .held_menus
                .as_ref()
                .is_none_or(|held| held.is_empty())
            {
                recorded.menus.native_menu_open = false;
            }
            sender
        };
        if let Some(sender) = sender {
            let _ = sender.send(pick);
            true
        } else {
            false
        }
    }
}
#[cfg(all(feature = "preview", target_os = "macos"))]
pub(super) fn show_popup(
    items: Vec<super::NativeMenuItem>,
    bounds: gpui::Bounds<gpui::Pixels>,
) -> futures::channel::oneshot::Receiver<Option<String>> {
    let (answer, reply) = futures::channel::oneshot::channel();
    let (ids, options): (Vec<_>, Vec<_>) = items
        .into_iter()
        .map(|item| {
            (
                item.id,
                gpui_macos::PopupOption {
                    title: item.title,
                    symbol: item.symbol,
                    checked: item.checked,
                    enabled: item.enabled,
                    separator: item.separator,
                },
            )
        })
        .unzip();
    gpui_macos::show_popup(options, bounds, move |index| {
        let _ = answer.send(index.and_then(|i| ids.get(i).cloned()));
    });
    reply
}
