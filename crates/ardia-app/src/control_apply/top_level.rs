use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::model::TabPin;

use super::{Placement, Runner, Space};

impl Runner<'_> {
    pub(super) fn top_placement(&self, ids: &[TabId], to: &Space) -> Placement {
        let state = self.s();
        let section = |id: &TabId| {
            let tab = state.tab(id.as_str())?;
            state
                .in_pinned_container(id.as_str())
                .then(|| tab.pin.as_ref().is_none_or(TabPin::is_row))
        };
        let row = section(&ids[0]);
        Placement {
            pinned: row.is_some(),
            row,
            group: row.is_none().then_some(None),
            before: self
                .besides_own_group(ids, to)
                .filter(|id| section(id) == row),
        }
    }

    pub(super) fn move_top_level(&self, ids: &[TabId], to: &Space, placement: &Placement) {
        let state = self.s();
        let row = placement.row;
        if ids.iter().any(|id| {
            state.group_of(id.as_str()).is_some()
                || state
                    .tab(id.as_str())
                    .and_then(|t| t.pin.as_ref())
                    .map(TabPin::is_row)
                    != row
        }) {
            self.act(Action::PinTabs {
                tabs: ids.to_vec(),
                pin: row.map(|row| if row { TabPin::Row } else { TabPin::TILE }),
            });
        }
        self.act(Action::MoveTabs {
            tabs: ids.to_vec(),
            window: to.window.clone(),
            before: placement.before.clone(),
        });
    }
}
