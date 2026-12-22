use std::sync::Arc;

use ardia_state::TabId;
use ardia_state::tabs::Tab;
use ardia_state::windows::Popover;
use gpui::AnyElement;

use super::BrowserWindowView;
use crate::content::find_bar::{find_bar, find_bar_claim, find_bar_rect, fit_split_finds};
use crate::popovers::closing::SitePanelFrame;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::overlay_stage::{StageClaim, StageKey, measured_height};
use crate::window::page_overlays::{HandoffCard, handoff_rect};

pub(super) struct Sources<'a> {
    pub finds: &'a [(Arc<Tab>, Rect, bool)],
    pub find_plate: Option<Rect>,
    pub site_panels: &'a SitePanelFrame,
    pub sidebar_toggle: bool,
    pub handoffs: &'a [(TabId, HandoffCard)],
    pub alert: Option<Rect>,
}

fn stock_owns(stock_shown: bool, attached: &[TabId], mounted: &[TabId], tab: &TabId) -> bool {
    stock_shown && (attached.contains(tab) || !mounted.contains(tab))
}

fn fits_find(pane: &Rect, corner_plate: Option<Rect>) -> bool {
    find_bar_rect(*pane, corner_plate).bottom() <= pane.bottom()
}

impl BrowserWindowView {
    pub(super) fn find_bounds(
        &self,
        page: Rect,
        stock_shown: bool,
        find_target: Option<&TabId>,
        find_plate: Option<Rect>,
    ) -> Vec<(Arc<Tab>, Rect, bool)> {
        let mut finds: Vec<(Arc<Tab>, Rect, bool)> = self
            .find_panes()
            .into_iter()
            .filter_map(|tab| {
                let rect = if stock_owns(
                    stock_shown,
                    &self.stock_attached,
                    &self.mounted_viewports,
                    &tab.id,
                ) {
                    self.active_pane(page, &tab.id)
                } else {
                    crate::window::viewports::shown_rect(self.gpui_window, &tab.id)
                        .filter(|pane| fits_find(pane, find_plate))?
                };
                let live = find_target == Some(&tab.id);
                Some((tab, rect, live))
            })
            .collect();
        let stock_finds = finds
            .iter()
            .take_while(|(tab, _, _)| {
                stock_owns(
                    stock_shown,
                    &self.stock_attached,
                    &self.mounted_viewports,
                    &tab.id,
                )
            })
            .count();
        fit_split_finds(page, stock_shown, &mut finds[..stock_finds]);
        finds
    }

    pub(super) fn find_bar_on(
        &self,
        chrome: &Chrome,
        tab: &Tab,
        rect: Rect,
        corner_plate: Option<Rect>,
        live: bool,
        staged: bool,
    ) -> AnyElement {
        let replace = crate::content::find_bar::ReplaceRow {
            input: &self.replace_input,
            draft: self.find_memory.draft(&tab.id),
            note: self.host.replace_note(&tab.id),
        };
        let shift = staged.then(|| self.overlay_stage.shift(&StageKey::Find(tab.id.clone())));
        find_bar(
            chrome,
            self.find_memory
                .pane(
                    &tab.id,
                    rect,
                    corner_plate,
                    live.then_some(&self.find_input),
                )
                .shifted(shift),
            &tab.live.find,
            Some(replace),
        )
    }

    pub(super) fn pane_handoffs(
        &self,
        active: &TabId,
        active_card: Option<&HandoffCard>,
    ) -> Vec<(TabId, HandoffCard)> {
        let others = self
            .shown_split_panes()
            .into_iter()
            .filter(|tab| tab != active)
            .filter_map(|tab| {
                let card = self.host.page_overlay(&tab).handoff?;
                Some((tab, card))
            });
        active_card
            .map(|card| (active.clone(), card.clone()))
            .into_iter()
            .chain(others)
            .collect()
    }

    pub(super) fn overlay_claims(&self, chrome: &Chrome, sources: Sources) -> Vec<StageClaim> {
        let window = self.window_id.as_str();
        let page = chrome.layout.page();
        let mut claims: Vec<_> = sources
            .finds
            .iter()
            .map(|(tab, pane, _)| {
                let key = StageKey::Find(tab.id.clone());
                let mut rect = find_bar_claim(*pane, sources.find_plate, tab.live.find.replace);
                if let Some(height) = measured_height(window, &key) {
                    rect.h = height;
                }
                StageClaim { key, rect }
            })
            .collect();
        let panels = sources.site_panels;
        let zoom_shown = [&panels.leaving, &panels.active]
            .into_iter()
            .flatten()
            .any(|(panel, _)| panel.popover == Popover::Zoom);
        if zoom_shown && chrome.active.is_some() {
            claims.push(StageClaim {
                key: StageKey::Zoom,
                rect: crate::site::render::zoom_rect(chrome, page, sources.sidebar_toggle),
            });
        }
        claims.extend(sources.handoffs.iter().map(|(tab, card)| {
            let key = StageKey::Handoff(tab.clone());
            StageClaim {
                rect: handoff_rect(
                    chrome.layout,
                    self.active_pane(page, tab),
                    card,
                    measured_height(window, &key),
                ),
                key,
            }
        }));
        if let Some(rect) = sources.alert {
            claims.push(StageClaim {
                key: StageKey::MeetingAlert,
                rect,
            });
        }
        claims
    }
}

#[cfg(test)]
mod tests {
    use super::{fits_find, stock_owns};
    use crate::window::layout::Rect;
    use ardia_state::TabId;

    #[test]
    fn stock_owns_a_tab_it_shows_even_while_the_tab_is_a_mounted_viewport() {
        let tab = TabId::new("both");
        let attached = [tab.clone()];
        let mounted = [tab.clone()];
        assert!(stock_owns(true, &attached, &mounted, &tab));
        assert!(stock_owns(true, &[], &[], &tab));
        assert!(!stock_owns(true, &[], &mounted, &tab));
        assert!(!stock_owns(false, &attached, &[], &tab));
    }

    #[test]
    fn find_skips_a_viewport_strip_too_short_for_the_bar() {
        assert!(fits_find(&Rect::new(0., 40., 400., 300.), None));
        assert!(!fits_find(&Rect::new(0., 40., 400., 10.), None));
        assert!(!fits_find(&Rect::new(0., 40., 400., 0.), None));
    }

    #[test]
    fn find_skips_a_viewport_strip_whose_bar_the_corner_plate_pushes_out() {
        let strip = Rect::new(0., 40., 400., 80.);
        let plate = Rect::new(200., 0., 200., 100.);
        assert!(fits_find(&strip, None));
        assert!(!fits_find(&strip, Some(plate)));
    }
}
