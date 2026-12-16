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

    fn row_group(&self, key: &TabId) -> Option<&GroupId> {
        let tab = self
            .lanes
            .splits
            .get(key)
            .and_then(|row| row.panes.first())
            .unwrap_or(key);
        self.lanes.groups.get(tab)
    }

    pub(super) fn aim_gap(&mut self, spot: DropSpot) {
        self.aim.spot = Some(spot.clone());
        self.aim.gap = Some(spot);
        let Some(DropSpot::BeforeRow(key) | DropSpot::AfterRow(key)) = &self.aim.spot else {
            return;
        };
        if self
            .row_group(key)
            .is_none_or(|group| self.moves_within(group))
        {
            return;
        }
        let frames = &self.aim.frames;
        let Some(index) = frames.iter().position(|f| f.tab == *key) else {
            return;
        };
        let row = &frames[index];
        let before = matches!(self.aim.spot, Some(DropSpot::BeforeRow(_)));
        if before {
            let above = frames[..index].last();
            if let Some(source) = &self.aim.source
                && source.hidden_folder.is_some()
                && source.lane == row.lane
                && source.top < row.top
                && above.is_none_or(|prev| prev.top < source.top)
                && self.moving.len() <= source.panes
            {
                self.aim.spot = None;
                return;
            }
            if let Some(prev) = above
                && prev.lane == row.lane
                && prev.hidden_folder.is_some()
                && self
                    .row_group(&prev.tab)
                    .is_some_and(|group| self.moves_within(group))
            {
                self.aim.spot = Some(DropSpot::AfterRow(prev.tab.clone()));
                self.aim.gap = self.aim.spot.clone();
                return;
            }
        }
        let Some(folder) = &row.hidden_folder else {
            return;
        };
        let in_folder = |frame: &&RowFrame| frame.hidden_folder.as_ref() == Some(folder);
        self.aim.gap = if before {
            frames
                .iter()
                .find(in_folder)
                .map(|f| DropSpot::BeforeRow(f.tab.clone()))
        } else {
            frames
                .iter()
                .rfind(in_folder)
                .map(|f| DropSpot::AfterRow(f.tab.clone()))
        };
    }
}
