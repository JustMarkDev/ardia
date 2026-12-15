use super::*;

pub(super) fn visible_group<'a>(
    mut group: &'a GroupId,
    heads: &'a FoldedHeads,
) -> (&'a GroupId, Option<TabId>) {
    let mut visible = (group, None);
    let mut child = None;
    for _ in 0..heads.len() {
        let key = drag_motion::group_row_key(group);
        let Some(head) = heads.get(&key) else {
            break;
        };
        if head.collapsed {
            visible = (group, child);
        }
        let Some(parent) = head.parent.as_ref() else {
            break;
        };
        child = Some(key);
        group = parent;
    }
    visible
}

impl DropContext {
    pub fn row_spot(&self, spot: DropSpot) -> DropSpot {
        let panes = |key: &TabId| self.splits.get(key).map(|split| &split.panes);
        match spot {
            DropSpot::BeforeRow(key) => match panes(&key).and_then(|p| p.first()) {
                Some(first) => DropSpot::BeforeRow(first.clone()),
                None => DropSpot::BeforeRow(key),
            },
            DropSpot::AfterRow(key) => match panes(&key).and_then(|p| p.last()) {
                Some(last) => DropSpot::AfterRow(last.clone()),
                None => DropSpot::AfterRow(key),
            },
            spot => spot,
        }
    }

    pub(super) fn gap_spot(&self, state: &ActiveDrag, spot: DropSpot) -> DropSpot {
        let anchor = |tab: TabId| {
            self.groups
                .get(&tab)
                .filter(|id| !state.moves_within(id))
                .and_then(|id| visible_group(id, &self.folded).1)
                .unwrap_or(tab)
        };
        match self.row_spot(spot) {
            DropSpot::BeforeRow(key) => DropSpot::BeforeRow(anchor(key)),
            DropSpot::AfterRow(key) => DropSpot::AfterRow(anchor(key)),
            spot => spot,
        }
    }
}

impl ActiveDrag {
    fn moves_within(&self, group: &GroupId) -> bool {
        if self.subject.is_group_or_folder() {
            return false;
        }
        let inside = |tab: &TabId| self.lanes.groups.get(tab) == Some(group);
        if self.moving.is_empty() {
            inside(&self.tab)
        } else {
            self.moving.iter().all(inside)
        }
    }

    pub(super) fn preview_gap(&self, spot: &DropSpot) -> DropSpot {
        let (DropSpot::BeforeRow(key) | DropSpot::AfterRow(key)) = spot else {
            return spot.clone();
        };
        let tab = self
            .lanes
            .splits
            .get(key)
            .and_then(|row| row.panes.first())
            .unwrap_or(key);
        let Some(group) = self.lanes.groups.get(tab) else {
            return spot.clone();
        };
        let frames = &self.aim.frames;
        let Some(folder) = frames
            .iter()
            .find(|f| f.tab == *key)
            .and_then(|f| f.hidden_folder.as_ref())
        else {
            return spot.clone();
        };
        if self.moves_within(group) {
            return spot.clone();
        }
        let in_folder = |frame: &&RowFrame| frame.hidden_folder.as_ref() == Some(folder);
        match spot {
            DropSpot::BeforeRow(_) => frames
                .iter()
                .find(in_folder)
                .map(|f| DropSpot::BeforeRow(f.tab.clone())),
            _ => frames
                .iter()
                .rfind(in_folder)
                .map(|f| DropSpot::AfterRow(f.tab.clone())),
        }
        .unwrap_or_else(|| spot.clone())
    }
}
