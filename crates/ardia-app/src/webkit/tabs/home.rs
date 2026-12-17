use ardia_state::TabId;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::PageEngine;
use ardia_state::new_tab_home::NewTabHome;

use crate::coordinator::AppCoordinator;
use crate::new_tab_pages::home_after_document_commit;

impl AppCoordinator {
    pub(super) fn webkit_page_address(
        &self,
        listed: &ardia_state::tabs::Tab,
        url: &str,
        update: &mut PageUpdate,
    ) {
        update.url = Some(url.to_owned());
        self.forget_icon_left_behind(&listed.id, url, update);
        if listed.favicon.is_some() && update.favicon.is_none() {
            self.move_webkit_icon_with_its_document(&listed.id, url);
        }
    }

    pub(super) fn webkit_address_changed(&self, tab: &TabId, url: &str, previous: &str) {
        self.note_site_visit(tab, PageEngine::Webkit, url);
        self.note_webkit_site(tab, url);
        self.follow_site_choice(tab, PageEngine::Webkit, url, previous);
    }

    pub(super) fn apply_webkit_commit(&self, listed: &ardia_state::tabs::Tab, url: &str) {
        let home = home_after_document_commit(listed, url);
        let discarded = crate::media::can_resume_discarded_page(listed);
        if home.is_none() && !discarded {
            return;
        }
        let mut update = PageUpdate {
            new_tab_home: home,
            discarded: discarded.then_some(false),
            ..Default::default()
        };
        let opening = home == Some(Some(NewTabHome::Committed));
        if opening {
            self.webkit_page_address(listed, url, &mut update);
        }
        self.dispatch_quietly(Action::UpdatePage {
            tab: listed.id.clone(),
            update,
        });
        if opening && url != listed.url {
            self.webkit_address_changed(&listed.id, url, &listed.url);
        }
    }

    pub(super) fn apply_webkit_crash(&self, listed: &ardia_state::tabs::Tab) {
        self.finish_webkit_load(&listed.id);
        self.webkit_media_closed(&listed.id);
        self.dispatch_quietly(Action::UpdatePage {
            tab: listed.id.clone(),
            update: PageUpdate {
                loading: Some(false),
                fullscreen: Some(false),
                new_tab_home: (listed.live.new_tab_home == Some(NewTabHome::Opening))
                    .then_some(Some(NewTabHome::Opening)),
                ..PageUpdate::default()
            },
        });
    }
}
