use super::*;

pub(crate) struct FlatFold {
    items: Vec<Item>,
    frames: Vec<Frame>,
    resizing: bool,
}

pub(super) struct Frame {
    range: std::ops::Range<usize>,
    id: GroupId,
    level: usize,
    surface: (Hsla, Hsla, bool),
    collapsed: bool,
    kept: Vec<usize>,
    gap: f32,
    opacity: f32,
}

impl Frame {
    pub(super) fn background(self, window: &str, tops: &[f32], open: f32) -> Option<AnyElement> {
        let open = open * self.opacity;
        let top = tops[self.range.start];
        let height = tops[self.range.end] - top - sidebar::row_gap();
        if height <= 2.0 * sidebar::GROUP_BORDER || open <= 0.0 {
            return None;
        }
        let indent = 1.0 + self.level as f32 * open;
        let (fill, stroke, tinted) = self.surface;
        Some(
            Pushed {
                window: window.to_owned(),
                group: self.id,
                child: group_box(fill, stroke, if tinted { open } else { 0.0 })
                    .top(px(top))
                    .left(px(MEMBER_SIDES.0 * indent))
                    .right(px(MEMBER_SIDES.1 * indent))
                    .h(px(height))
                    .into_any_element(),
            }
            .into_any_element(),
        )
    }
}

struct Item {
    member: FoldMember,
    depth: f32,
    visibility: f32,
}

impl FlatFold {
    pub(super) fn new(
        c: &Chrome,
        children: &[Entry],
        rows: &FoldedRows,
        group: &TabGroup,
        depth: usize,
        moving: &crate::sidebar::MotionRows,
    ) -> Option<Self> {
        if !children.iter().any(|e| matches!(e, Entry::Group { .. })) {
            return None;
        }
        #[cfg(test)]
        FLAT_LISTS_BUILT.set(FLAT_LISTS_BUILT.get() + 1);
        let mut fold = Self {
            items: Vec::new(),
            frames: Vec::new(),
            resizing: !group.collapsed
                || FOLD_DEFICITS.with_borrow(|folds| folds.contains_key(&group.id)),
        };
        fold.collect(c, children, rows, depth, &mut Vec::new(), moving);
        Some(fold)
    }

    fn collect<'a>(
        &mut self,
        c: &Chrome,
        children: &'a [Entry],
        rows: &FoldedRows,
        depth: usize,
        parents: &mut Vec<(FoldedRows<'a>, Vec<usize>)>,
        moving: &crate::sidebar::MotionRows,
    ) {
        let level = parents.len();
        for child in children {
            let Entry::Group {
                group, children, ..
            } = child
            else {
                for (parent, kept) in parents.iter_mut() {
                    if parent.keeps(child) {
                        kept.push(self.items.len());
                    }
                }
                self.items.push(Item {
                    member: FoldMember {
                        element: entry_at(
                            c,
                            child,
                            moving,
                            Some(depth),
                            level > 0 && self.resizing,
                        ),
                        height: sidebar::row_height(),
                        kept: rows.keeps(child),
                    },
                    depth: level as f32,
                    visibility: 1.,
                });
                continue;
            };
            let start = self.items.len();
            let inner = FoldedRows::new(c.state, c.window.id.as_str(), group);
            let (count, extra) = inner.summary(children);
            let state = HeaderState {
                height: entry_height(c.state, c.window.id.as_str(), child),
                shows_extra: group.collapsed && extra,
                holds_a_shown_tab: count > 0,
            };
            let gap = head_gap(children.first());
            let head = sidebar::GROUP_BORDER + sidebar::row_height() + gap;
            self.items.push(Item {
                member: FoldMember {
                    element: div()
                        .pt(px(sidebar::GROUP_BORDER))
                        .child(slots::group_row(c, Arc::clone(group), state))
                        .into_any_element(),
                    height: head - sidebar::row_gap(),
                    kept: false,
                },
                depth: level as f32,
                visibility: 1.,
            });
            parents.push((inner, Vec::new()));
            self.collect(c, children, rows, depth, parents, moving);
            let (_, kept) = parents.pop().unwrap();
            let padding = if start + 1 == self.items.len() {
                sidebar::GROUP_BORDER + sidebar::row_gap()
            } else {
                sidebar::GROUP_INSET
            };
            self.items.push(Item {
                member: FoldMember {
                    element: div().into_any_element(),
                    height: padding - sidebar::row_gap(),
                    kept: false,
                },
                depth: level as f32,
                visibility: 1.,
            });
            self.frames.push(Frame {
                range: start..self.items.len(),
                id: group.id.clone(),
                level,
                collapsed: group.collapsed,
                kept,
                gap,
                opacity: 1.,
                surface: group_surface(group.color, (c.p.group_box, c.p.group_stroke)),
            });
        }
    }

    fn apply_inner_folds(&mut self, ui: &mut motion::GroupUi) {
        for frame in &self.frames {
            let (open, _) = ui.open(&frame.id, !frame.collapsed);
            if open >= 1.0 {
                continue;
            }
            let start = frame.range.start;
            let end = frame.range.end - 1;
            self.items[start].member.height -= frame.gap * (1.0 - open);
            if frame.kept.is_empty() {
                let padding = &mut self.items[end].member.height;
                *padding = sidebar::GROUP_BORDER + (*padding - sidebar::GROUP_BORDER) * open;
            }
            for (index, item) in self.items[..end].iter_mut().enumerate().skip(start + 1) {
                if item.member.kept || frame.kept.binary_search(&index).is_ok() {
                    let depth = (frame.level + 1) as f32;
                    item.depth = depth + (item.depth - depth) * open;
                } else {
                    item.visibility *= open;
                }
            }
        }
        for frame in &mut self.frames {
            frame.opacity = self.items[frame.range.start].visibility;
        }
    }

    pub(super) fn has_nested_kept(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.depth > 0. && item.member.kept)
    }

    pub(super) fn members(
        mut self,
        open: f32,
        ui: &mut motion::GroupUi,
    ) -> (Vec<FoldMember>, Vec<Frame>) {
        if open > 0.0 {
            self.apply_inner_folds(ui);
        }
        let members = self
            .items
            .into_iter()
            .map(|item| item.into_member(open))
            .collect();
        (members, self.frames)
    }
}

impl Item {
    fn into_member(self, open: f32) -> FoldMember {
        let mut member = self.member;
        let inset = self.depth * open;
        if inset <= 0.0 {
            return member;
        }
        let gap = sidebar::row_gap();
        member.height = (member.height + gap) * self.visibility - gap;
        member.element = div()
            .opacity(self.visibility)
            .pl(px(MEMBER_SIDES.0 * inset))
            .pr(px(MEMBER_SIDES.1 * inset))
            .when(!member.kept, |row| {
                let clip = ((member.height + gap) * open - gap).max(0.0);
                row.h(px(clip)).overflow_hidden()
            })
            .child(member.element)
            .into_any_element();
        member
    }
}
