use super::*;
use crate::groups::ClosedGroupInfo;
use crate::json::Fields;

const CLOSED_CHROMIUM_IDS: &str = "chromiumGroupIds";
const CHROMIUM_GROUP_ID: &str = "chromiumGroupId";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupPatch {
    pub chromium_group_id: Option<String>,
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub color: Option<Option<GroupColor>>,
    pub collapsed: Option<bool>,
    pub pinned: Option<bool>,
    pub shown_tab_ids: Option<Vec<TabId>>,
    pub auto_ungroup: Option<bool>,
}

impl GroupPatch {
    pub(crate) fn apply_to(self, group: &mut TabGroup) {
        if let Some(id) = self.chromium_group_id {
            group.set_chromium_group_id(id);
        }
        if let Some(name) = self.name {
            group.name = name.trim().to_owned();
        }
        if let Some(icon) = self.icon {
            group.icon = icon;
        }
        if let Some(color) = self.color {
            group.color = color;
        }
        if let Some(collapsed) = self.collapsed {
            group.collapsed = collapsed;
        }
        if let Some(auto_ungroup) = self.auto_ungroup {
            group.auto_ungroup = auto_ungroup;
        }
        if let Some(shown) = self.shown_tab_ids {
            group.shown_tab_ids = (!shown.is_empty()).then_some(shown);
        }
    }
}

impl TabGroup {
    pub fn info(&self) -> ClosedGroupInfo {
        ClosedGroupInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            color: self.color,
            pinned: self.pinned,
            auto_ungroup: self.auto_ungroup && self.pinned_opener_id.is_none(),
            extra: Fields::new(),
        }
    }

    pub(crate) fn reopened_id(taken: &groups::Groups, id: &GroupId, ids: &IdGen) -> GroupId {
        if taken.contains_key(id) {
            ids.group()
        } else {
            id.clone()
        }
    }

    pub(crate) fn closed_chromium_ids<'a>(
        groups: &groups::Groups,
        ids: impl Iterator<Item = &'a GroupId>,
    ) -> Fields {
        let tokens: Fields = ids
            .filter_map(|id| {
                let token = groups.get(id)?.chromium_group_id()?;
                Some((id.to_string(), token.into()))
            })
            .collect();
        let mut extra = Fields::new();
        if !tokens.is_empty() {
            extra.insert(CLOSED_CHROMIUM_IDS.into(), tokens.into());
        }
        extra
    }

    pub(crate) fn chromium_id_restorer<'a>(
        groups: &groups::Groups,
        extra: &'a Fields,
    ) -> impl FnMut(&mut TabGroup, &GroupId) + 'a {
        let saved = extra
            .get(CLOSED_CHROMIUM_IDS)
            .and_then(|ids| ids.as_object());
        let mut claimed = HashSet::new();
        if saved.is_some() {
            for group in groups.values() {
                if let Some(token) = group.chromium_group_id() {
                    claimed.insert((group.profile_id.clone(), token.to_owned()));
                }
            }
        }
        move |group, original| {
            if let Some(token) = saved
                .and_then(|ids| ids.get(original.as_str()))
                .and_then(|id| id.as_str())
                && claimed.insert((group.profile_id.clone(), token.to_owned()))
            {
                group.set_chromium_group_id(token.to_owned());
            }
        }
    }

    pub fn chromium_group_id(&self) -> Option<&str> {
        self.extra.get(CHROMIUM_GROUP_ID)?.as_str()
    }

    pub(crate) fn set_chromium_group_id(&mut self, id: String) {
        self.extra.insert(CHROMIUM_GROUP_ID.into(), id.into());
    }
}
