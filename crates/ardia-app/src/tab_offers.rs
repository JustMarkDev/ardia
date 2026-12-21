use ardia_engine::{EngineBackend, EngineWindowId, TabOffer};
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;

use crate::coordinator::AppCoordinator;

const CHROMIUM_NEW_TAB_HOSTS: [&str; 3] = ["newtab", "new-tab-page", "new-tab-page-third-party"];

fn adopts_engine_offers(backend: EngineBackend) -> bool {
    matches!(backend, EngineBackend::Linux | EngineBackend::Windows)
}

fn adopted_count(backend: EngineBackend) -> &'static str {
    match backend {
        EngineBackend::Windows => "windows_engine_tabs_adopted",
        _ => "linux_engine_tabs_adopted",
    }
}

fn rerouted_count(backend: EngineBackend) -> &'static str {
    match backend {
        EngineBackend::Windows => "windows_chromium_new_tabs_rerouted",
        _ => "linux_chromium_new_tabs_rerouted",
    }
}

pub fn is_chromium_new_tab_page(url: &str) -> bool {
    if ardia_state::tabs::is_new_tab_address(url) {
        return true;
    }
    let url = url.trim();
    let scheme = "chrome://";
    let Some(rest) = url
        .get(..scheme.len())
        .filter(|given| given.eq_ignore_ascii_case(scheme))
        .and_then(|_| url.get(scheme.len()..))
    else {
        return false;
    };
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    CHROMIUM_NEW_TAB_HOSTS
        .iter()
        .any(|known| host.eq_ignore_ascii_case(known))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfferPrivacy {
    Regular,
    Private,
    Unknown,
}

impl AppCoordinator {
    pub(crate) fn finish_adopting_offer(&self, tab: ardia_engine::EngineTabId, inserted: bool) {
        let (adopted, new_tab_page) = {
            let mut bridge = self.bridge.lock();
            if !inserted {
                bridge.extension_windows.placements.remove(&tab);
            }
            let adopted = bridge.adopting_offers.remove(&tab);
            let new_tab_page = if inserted {
                bridge.new_tab_offers.contains(&tab)
            } else {
                bridge.new_tab_offers.remove(&tab)
            };
            (adopted, new_tab_page)
        };
        if adopted && inserted {
            ardia_telemetry::counts::count(if new_tab_page {
                rerouted_count(self.backend())
            } else {
                adopted_count(self.backend())
            });
        }
    }

    pub(crate) fn forget_new_tab_offer(&self, tab: ardia_engine::EngineTabId) {
        self.bridge.lock().new_tab_offers.remove(&tab);
    }

    pub(crate) fn take_tab_offer(&self, offer: TabOffer) {
        if !adopts_engine_offers(self.backend()) {
            log::info!(
                "the engine offered a tab for {} that this host doesn't adopt",
                offer.url
            );
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let refuse = |why: &str| {
            if let Err(problem) = engine.refuse_offer(&offer.id) {
                log::debug!("an offered tab ({why}) couldn't be refused: {problem}");
            }
        };
        let new_tab_page = is_chromium_new_tab_page(&offer.url);
        let target = if new_tab_page {
            self.window_for_new_tab_offer(&offer)
                .and_then(|window| self.engine_window(&window).map(|engine| (engine, window)))
        } else {
            self.window_for_offer(&offer)
        };
        let Some((engine_window, window)) = target else {
            log::info!("the engine offered a tab while no Ardia window takes tabs");
            refuse("no window");
            return;
        };
        match engine.adopt_offer(engine_window, &offer.id) {
            Ok(tab) => {
                let mut bridge = self.bridge.lock();
                bridge.adopting_offers.insert(tab);
                if new_tab_page {
                    bridge.new_tab_offers.insert(tab);
                }
                drop(bridge);
                if offer.target_window == Some(engine_window) {
                    self.note_extension_tab_placement(tab, offer.before);
                }
                if new_tab_page {
                    log::info!(
                        "{tab}, Chromium's New Tab page, is joining {window} as Ardia's New Tab"
                    );
                } else {
                    log::info!("{tab}, which Chromium opened on its own, is joining {window}");
                }
            }
            Err(problem) => {
                log::warn!("a tab Chromium opened couldn't join {window}: {problem}");
                refuse("adoption failed");
            }
        }
    }

    pub(crate) fn window_for_new_tab_offer(&self, offer: &TabOffer) -> Option<WindowId> {
        let kind = match self.offer_privacy(offer) {
            OfferPrivacy::Regular => WindowKind::Main,
            OfferPrivacy::Private => WindowKind::Incognito,
            OfferPrivacy::Unknown => return None,
        };
        let browser = |engine_window: EngineWindowId| {
            self.attached_window_of_kind(engine_window, |shown| shown == kind)
        };
        offer
            .target_window
            .and_then(browser)
            .or_else(|| offer.window.and_then(browser))
            .or_else(|| self.window_for_new_tabs(offer.profile_id).and_then(browser))
            .or_else(|| {
                (kind == WindowKind::Main)
                    .then(|| self.window_for_new_tabs(None))
                    .flatten()
                    .and_then(browser)
            })
            .map(|(_, window)| window)
    }

    fn offer_privacy(&self, offer: &TabOffer) -> OfferPrivacy {
        let Some(profile) = offer.profile_id else {
            return OfferPrivacy::Regular;
        };
        match self.profile_owner(profile) {
            Some(known) if known.owner.is_private() => OfferPrivacy::Private,
            Some(_) => OfferPrivacy::Regular,
            None => OfferPrivacy::Unknown,
        }
    }

    pub(crate) fn window_for_offer(&self, offer: &TabOffer) -> Option<(EngineWindowId, WindowId)> {
        let privacy = self.offer_privacy(offer);
        let fits = move |kind: WindowKind| match privacy {
            OfferPrivacy::Regular => kind.has_tabs() && kind != WindowKind::Incognito,
            OfferPrivacy::Private => kind == WindowKind::Incognito,
            OfferPrivacy::Unknown => false,
        };
        let takes_tabs =
            |engine_window: EngineWindowId| self.attached_window_of_kind(engine_window, fits);
        offer
            .target_window
            .and_then(takes_tabs)
            .or_else(|| offer.window.and_then(takes_tabs))
            .or_else(|| {
                self.window_for_new_tabs(offer.profile_id)
                    .and_then(takes_tabs)
            })
            .or_else(|| {
                (privacy == OfferPrivacy::Regular)
                    .then(|| self.front_regular_window_taking_tabs())
                    .flatten()
            })
    }

    fn attached_window_of_kind(
        &self,
        engine_window: EngineWindowId,
        wanted: impl Fn(WindowKind) -> bool,
    ) -> Option<(EngineWindowId, WindowId)> {
        let window = self.state_window(engine_window)?;
        self.store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|shown| wanted(shown.kind))
            .then_some((engine_window, window))
    }

    fn front_regular_window_taking_tabs(&self) -> Option<(EngineWindowId, WindowId)> {
        let state = self.store().snapshot();
        let bridge = self.bridge.lock();
        state
            .focus_order
            .iter()
            .chain(state.window_order.iter())
            .filter(|id| {
                state.window(id.as_str()).is_some_and(|shown| {
                    shown.kind.has_tabs() && shown.kind != WindowKind::Incognito
                })
            })
            .find_map(|id| {
                bridge
                    .windows
                    .by_left(id)
                    .map(|engine| (*engine, id.clone()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_chromiums_new_tab_page_counts() {
        for url in [
            "chrome://newtab/",
            "chrome://new-tab-page/",
            "CHROME://New-Tab-Page",
            "chrome://new-tab-page-third-party/?x=1",
            "chrome://newtab/#most-visited",
        ] {
            assert!(is_chromium_new_tab_page(url), "{url}");
        }
        for url in [
            "https://new-tab-page.example/",
            "chrome://new-tab-pages/",
            "chrome://history/",
            "about:blank",
            "",
        ] {
            assert!(!is_chromium_new_tab_page(url), "{url}");
        }
    }
}
