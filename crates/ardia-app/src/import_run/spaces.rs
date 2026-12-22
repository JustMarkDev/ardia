use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct IncomingTab {
    pub url: String,
    pub title: String,
    pub custom_title: Option<String>,
    pub pin: Option<ardia_state::model::TabPin>,
    pub split_id: Option<String>,
}

impl IncomingTab {
    pub(crate) fn from_tab(tab: &ImportedTab, pin: Option<ardia_state::model::TabPin>) -> Self {
        IncomingTab {
            url: tab.url.clone(),
            title: tab.title.clone(),
            custom_title: tab.custom_title.clone(),
            pin,
            split_id: tab.split_id.clone(),
        }
    }

    pub(crate) fn from_pin(node: &PinNode, split_id: Option<String>) -> Self {
        IncomingTab {
            url: node.url.clone().unwrap_or_default(),
            title: node
                .page_title
                .clone()
                .unwrap_or_else(|| node.title.clone()),
            custom_title: node.page_title.is_some().then(|| node.title.clone()),
            pin: Some(ardia_state::model::TabPin::Row),
            split_id,
        }
    }
}

pub fn profile_color_for(hex: &str) -> Option<ardia_theme::tokens::ProfileColor> {
    use ardia_theme::tokens::ProfileColor;
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    let value = u32::from_str_radix(digits.get(..6)?, 16).ok()?;
    let channel = |shift: u32| ((value >> shift) & 255) as f64 / 255.0;
    let (r, g, b) = (channel(16), channel(8), channel(0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max - min < 0.08 {
        return Some(ProfileColor::Neutral);
    }
    let mut hue = if max == r {
        ((g - b) / (max - min) + 6.0) % 6.0
    } else if max == g {
        (b - r) / (max - min) + 2.0
    } else {
        (r - g) / (max - min) + 4.0
    };
    hue *= 60.0;
    let hues = [
        (ProfileColor::Red, 0.0),
        (ProfileColor::Orange, 25.0),
        (ProfileColor::Yellow, 45.0),
        (ProfileColor::Green, 140.0),
        (ProfileColor::Blue, 210.0),
        (ProfileColor::Purple, 265.0),
        (ProfileColor::Pink, 330.0),
        (ProfileColor::Red, 360.0),
    ];
    hues.iter()
        .fold(hues[0], |best, c| {
            if (c.1 - hue).abs() < (best.1 - hue).abs() {
                *c
            } else {
                best
            }
        })
        .0
        .into()
}

impl AppCoordinator {
    pub(super) fn import_destination(
        &self,
        index: usize,
        target: &ProfileId,
        name: &str,
        look: Option<(&Option<String>, &Option<String>)>,
        share_with: Option<&ProfileId>,
    ) -> Option<ProfileId> {
        if index == 0 {
            return Some(target.clone());
        }
        let name = if name.trim().is_empty() {
            "Space"
        } else {
            name
        };
        if let Some(existing) = crate::import_clash::replacing(&self.store.snapshot(), name) {
            return Some(existing);
        }
        let (color, icon) = look.map_or((None, None), |(color, emoji)| {
            (color.as_deref().and_then(profile_color_for), emoji.clone())
        });
        let made = self
            .dispatch_quietly(ardia_state::Action::CreateProfile {
                name: if name.trim().is_empty() {
                    "Space".to_owned()
                } else {
                    name.to_owned()
                },
                color,
                icon,
            })
            .and_then(|outcome| outcome.profile)?;
        if let Some(head) = share_with {
            let _ = self.dispatch_quietly(ardia_state::Action::ShareProfileData {
                profile: made.clone(),
                with: head.clone(),
            });
        }
        Some(made)
    }

    pub(crate) fn import_space(
        &self,
        profile: &ProfileId,
        space: &SpaceSuggestion,
    ) -> (usize, usize) {
        let splits_before = self.store.snapshot().splits.len();
        let (mut count, mut skipped, mut groups) = (0, 0, 0);
        if !space.favorites.is_empty() {
            count += self.import_favorites(profile, &space.favorites);
        }
        let mut made_rows = 0usize;
        let mut last_pinned: Option<ardia_state::TabId> = None;
        let mut row_run: Vec<IncomingTab> = Vec::new();
        let flush_rows = |row_run: &mut Vec<IncomingTab>,
                          last_pinned: &mut Option<ardia_state::TabId>,
                          made_rows: &mut usize,
                          count: &mut usize| {
            if row_run.is_empty() {
                return;
            }
            let added =
                self.import_tab_list_after(profile, row_run, None, false, last_pinned.as_ref());
            if let Some(tail) = added.last() {
                *last_pinned = Some(tail.clone());
            }
            *made_rows += added.len();
            *count += added.len();
            row_run.clear();
        };
        for (index, node) in space.pinned.iter().enumerate() {
            match (&node.url, node.role.as_deref()) {
                (Some(_), _) => row_run.push(IncomingTab::from_pin(node, None)),
                (None, Some(crate::import_readers::SPLIT_ROLE)) => row_run.extend(
                    node.children
                        .iter()
                        .filter(|c| c.url.is_some())
                        .map(|c| IncomingTab::from_pin(c, Some(format!("pinned-{index}")))),
                ),
                (None, role)
                    if node.is_folder() && !role.is_some_and(|r| r.starts_with("live")) =>
                {
                    flush_rows(&mut row_run, &mut last_pinned, &mut made_rows, &mut count);
                    let (tabs, made, tail) =
                        self.import_folder_tree_after(profile, node, true, &mut skipped, None);
                    count += tabs;
                    groups += made;
                    if tail.is_some() {
                        last_pinned = tail;
                    }
                }
                _ => {}
            }
        }
        flush_rows(&mut row_run, &mut last_pinned, &mut made_rows, &mut count);
        let open: Vec<IncomingTab> = space
            .tabs
            .iter()
            .map(|t| {
                let mut tab = t.clone();
                tab.pinned = false;
                IncomingTab::from_tab(&tab, None)
            })
            .collect();
        let mut last_open: Option<ardia_state::TabId> = None;
        for node in &space.open_groups {
            if node.is_folder() && node.role.as_deref() != Some(crate::import_readers::SPLIT_ROLE) {
                let (tabs, made, tail) = self.import_folder_tree_after(
                    profile,
                    node,
                    false,
                    &mut skipped,
                    last_open.as_ref(),
                );
                count += tabs;
                groups += made;
                if tail.is_some() {
                    last_open = tail;
                }
            }
        }
        count += self
            .import_tab_list_after(profile, &open, Some("Imported"), false, last_open.as_ref())
            .len();
        ardia_telemetry::counts::add("imported_pinned_rows", made_rows as u64);
        ardia_telemetry::counts::add(
            "imported_splits",
            self.store
                .snapshot()
                .splits
                .len()
                .saturating_sub(splits_before) as u64,
        );
        self.bridge.lock().import_groups_made += groups;
        (count, skipped)
    }

    pub(super) fn import_favorites(&self, profile: &ProfileId, tabs: &[ImportedTab]) -> usize {
        let tiles: Vec<IncomingTab> = tabs
            .iter()
            .map(|t| {
                let mut tile = IncomingTab::from_tab(t, Some(ardia_state::model::TabPin::TILE));
                tile.split_id = None;
                tile
            })
            .collect();
        let before = self.bridge.lock().import_tabs_lost;
        let made = self.import_tab_list(profile, &tiles, None, false).len();
        let mut bridge = self.bridge.lock();
        bridge.import_favorites_lost += bridge.import_tabs_lost - before;
        bridge.import_tabs_lost = before;
        made
    }
}
