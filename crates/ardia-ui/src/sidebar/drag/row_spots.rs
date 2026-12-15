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

    pub(super) fn gap_spot(&self, spot: DropSpot) -> DropSpot {
        let anchor = |tab: TabId| {
            self.groups
                .get(&tab)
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
