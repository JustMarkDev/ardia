use ardia_state::TabId;
use ardia_ui::host::RetiringPage;
pub use ardia_webkit::retiring::*;

use super::{page, swap};
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn keep_retired(&self, tab: &TabId, retired: Retired) {
        keep_retired(self.retiring_owner, tab, retired);
    }

    pub(crate) fn retire_for_swap(&self, tab: &TabId) {
        release_orphans_here();
        let live = if page::has(tab) {
            Some(Retired::Webkit)
        } else {
            self.engine_tab(tab).map(Retired::Chromium)
        };
        let decision = hold_decision(
            swap::swapping(tab),
            self.retiring_visible(tab),
            retired_of(tab).is_some(),
            live,
        );
        if let Hold::Kept(retired) = decision {
            log::debug!("{tab} keeps its old {:?} page on screen", retired.engine());
        }
        match decision {
            Hold::LeftUnpainted => self.release_retiring(tab),
            Hold::NotHeld => {}
            Hold::Kept(Retired::Webkit) => {
                self.forget_webkit_page(tab);
                if page::hold_retiring(tab).is_some() {
                    self.keep_retired(tab, Retired::Webkit);
                }
            }
            Hold::Kept(Retired::Chromium(engine_tab)) => {
                let view = self
                    .side()
                    .and_then(|side| side.borrow_mut().views.remove(&engine_tab))
                    .or_else(|| {
                        self.engine()
                            .and_then(|engine| engine.native_view_handle(engine_tab).ok())
                    });
                self.unbind_tab(tab);
                if let Some(view) = view {
                    hold_chromium_view(tab, view);
                }
                self.keep_retired(tab, Retired::Chromium(engine_tab));
            }
        }
        self.mark_dirty();
    }

    pub(crate) fn release_retiring(&self, tab: &TabId) {
        let Some(retired) = take_retired(tab) else {
            return;
        };
        log::debug!("{tab} lets its old {:?} page go", retired.engine());
        match retired {
            Retired::Webkit => page::release_retiring(tab),
            Retired::Chromium(engine_tab) => {
                drop_chromium_view(tab);
                if let Some(engine) = self.engine() {
                    self.bridge.lock().closing_tabs.insert(engine_tab);
                    if let Err(problem) = engine.close(engine_tab)
                        && !problem.is_gone()
                    {
                        log::warn!("{tab}'s retired page didn't close: {problem}");
                    }
                    self.schedule_memory_trim();
                }
            }
        }
        if let Some(listed) = self.store().snapshot().tab(tab.as_str()) {
            if !hides_until_painted(listed.live.peek, false) {
                page::show_unpainted(tab);
            }
            self.touch(listed.window_id.clone());
        }
        self.mark_dirty();
    }

    pub(crate) fn retiring_visible(&self, tab: &TabId) -> bool {
        let new_tab_shown = self.bridge.lock().runtime(tab).new_tab_shown.is_some();
        let url = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|listed| listed.url.clone())
            .unwrap_or_default();
        self.tab_on_screen(tab) && web_view_visible(&url, new_tab_shown)
    }

    pub(crate) fn settle_retiring(&self) {
        release_orphans_here();
        for tab in retired_tabs_of(self.retiring_owner) {
            let gone = self.store().snapshot().tab(tab.as_str()).is_none();
            if gone || !swap::swapping(&tab) || !self.retiring_visible(&tab) {
                self.release_retiring(&tab);
            }
        }
    }

    pub fn retiring_page_of(&self, tab: &TabId) -> Option<RetiringPage> {
        let retired = retired_of(tab)?;
        let view = match retired {
            Retired::Webkit => page::retiring_view(tab)?,
            Retired::Chromium(_) => chromium_view(tab)?,
        };
        Some(RetiringPage {
            view,
            above: retired.shown_above(),
        })
    }
}
