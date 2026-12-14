use super::{Entry, Member, Slot, strip_group_width, top_key};
use crate::sidebar::strip_drag::{SlotKind, StripSlot, StripSnapshot};

#[derive(Clone, Copy)]
pub(super) struct DragGeometry {
    pub(super) origin_x: f32,
    pub(super) strip_bottom: f32,
    pub(super) reduced_motion: bool,
    pub(super) default_width: f32,
}

impl DragGeometry {
    pub(super) fn snapshot(
        self,
        state: &ardia_state::BrowserState,
        entries: &[Entry],
        slots: &[Slot],
    ) -> StripSnapshot {
        let strip_slots: Vec<StripSlot> = entries
            .iter()
            .filter(|e| !matches!(e, Entry::Dock(_)))
            .zip(slots.iter())
            .filter_map(|(e, slot)| {
                let key = top_key(e)?;
                let kind = match e {
                    Entry::Member(Member::Tab(id)) => SlotKind::Tab(id.clone()),
                    Entry::Member(Member::Split { tabs, .. }) => {
                        let lead = tabs.first()?.clone();
                        let split = state.split_of(lead.as_str());
                        let full = split.is_some_and(|s| {
                            s.tab_ids().len() >= ardia_state::splits::MAX_SPLIT_PANES
                        });
                        let stacked = split.is_some_and(|s| {
                            s.orientation == ardia_state::model::Orientation::Vertical
                        });
                        SlotKind::Split {
                            lead,
                            panes: tabs.clone(),
                            full,
                            stacked,
                        }
                    }
                    Entry::Group { id, collapsed, .. } => SlotKind::Group {
                        id: id.clone(),
                        chip_width: strip_group_width(state, id),
                        collapsed: *collapsed,
                    },
                    _ => return None,
                };
                Some(StripSlot {
                    key,
                    left: slot.left,
                    width: slot.width,
                    tabs: slot.tabs.clone(),
                    kind,
                })
            })
            .collect();

        StripSnapshot {
            origin_x: self.origin_x,
            strip_bottom: self.strip_bottom,
            hold_groups: state.settings.tab_hold == ardia_state::settings::TabHold::Group,
            reduced_motion: self.reduced_motion,
            default_width: self.default_width,
            slots: strip_slots,
        }
    }
}
