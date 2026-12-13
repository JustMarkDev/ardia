use std::sync::Arc;

use ardia_state::Action;
use ardia_state::tabs::Tab;
use ardia_ui::UiHost;

use super::AppCoordinator;
use crate::control_decide::{Opening, OpeningAsk, passing_gate};

pub(super) fn pop_out(app: &AppCoordinator, source: Arc<Tab>) {
    let ask = OpeningAsk {
        url: source.url.clone(),
        via: "newTab",
        window: Some(source.window_id.clone()),
        tab: None,
        profile: Some(source.profile_id.clone()),
    };
    app.decide_opening_then(ask, move |app, verdict| {
        let url = match verdict {
            Some(Opening::Cancel) => return,
            Some(Opening::Url(target)) => target,
            None => source.url.clone(),
        };
        let state = app.store().snapshot();
        let Some(tile) = state.tab(source.id.as_str()) else {
            return;
        };
        if !ardia_state::pin_share::is_top_app(tile)
            || tile.window_id != source.window_id
            || tile.profile_id != source.profile_id
            || tile.pinned_url != source.pinned_url
            || tile.url != source.url
            || tile.page.navigation_seq() != source.page.navigation_seq()
        {
            return;
        }
        let open = ardia_ui::host::top_app_popout(tile, url);
        passing_gate(|| {
            if app.dispatch_action(open).is_ok_and(|out| out.tab.is_some()) {
                app.dispatch(Action::ReturnToPinnedUrl {
                    tab: source.id.clone(),
                });
            }
        });
    });
}
