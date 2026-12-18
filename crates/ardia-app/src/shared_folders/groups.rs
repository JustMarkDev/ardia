use super::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Shown(GroupId),
    Hidden,
    Gone,
}

pub fn folder_place(s: &BrowserState, profile: &ProfileId, key: &str) -> Place {
    if !s.profiles.contains_key(profile) {
        return Place::Gone;
    }
    let mut order: Vec<&ardia_state::WindowId> = s.focus_order.iter().collect();
    for w in s.window_order.iter() {
        if !order.contains(&w) {
            order.push(w);
        }
    }
    let rank =
        |w: &ardia_state::WindowId| order.iter().position(|x| *x == w).unwrap_or(order.len());
    let regular =
        |w: &ardia_state::WindowId| s.windows.get(w).is_some_and(|w| w.kind == WindowKind::Main);
    let mut copies: Vec<_> = s
        .groups
        .values()
        .filter(|g| {
            g.pinned
                && g.parent_id.is_none()
                && g.profile_id == *profile
                && g.pin_key() == key
                && regular(&g.window_id)
        })
        .collect();
    copies.sort_by_key(|g| rank(&g.window_id));
    if let Some(first) = copies.first() {
        return Place::Shown(first.id.clone());
    }
    if s.persisted
        .parked_pins
        .get(profile)
        .is_some_and(|p| p.groups.iter().any(|g| g.id.as_str() == key))
    {
        return Place::Hidden;
    }
    let shows = s.windows.values().any(|w| {
        w.kind == WindowKind::Main
            && w.tab_ids
                .iter()
                .any(|id| s.tabs.get(id).is_some_and(|t| t.profile_id == *profile))
    });
    if shows { Place::Gone } else { Place::Hidden }
}

pub fn shared_group_of(
    s: &BrowserState,
    folders: &SharedFolders,
    group: &GroupId,
) -> Option<(ProfileId, String, Folder)> {
    let g = s.groups.get(group)?;
    if !g.pinned || g.parent_id.is_some() {
        return None;
    }
    let key = g.pin_key().to_owned();
    folders
        .bound(&g.profile_id, &key)
        .map(|f| (g.profile_id.clone(), key, f))
}

pub fn file_url_of(path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(percent_encode).collect();
    format!("file://{}/", encoded.join("/"))
}

fn percent_encode(part: &str) -> String {
    let mut out = String::new();
    for b in part.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn with_shared_group(
    s: &BrowserState,
    window: &ardia_state::WindowId,
    name: &str,
    ids: &ardia_state::IdGen,
    now: i64,
) -> Option<(BrowserState, GroupId)> {
    let w = s.windows.get(window)?;
    if w.kind != WindowKind::Main {
        return None;
    }
    let profile = w.profile_id.clone();
    let tab_id = ardia_state::TabId::from(ids.next("t"));
    let mut tab = ardia_state::tabs::Tab::new(
        tab_id.clone(),
        window.clone(),
        profile.clone(),
        sf::EMPTY_FOLDER_URL,
        now,
    );
    tab.title = sf::EMPTY_FOLDER_TITLE.into();
    tab.custom_title = Some(sf::EMPTY_FOLDER_TITLE.into());
    tab.page = ardia_state::model::TabPage::ASLEEP;
    let group_id = GroupId::from(ids.next("g"));
    let mut group = ardia_state::groups::TabGroup::new(
        group_id.clone(),
        window.clone(),
        profile,
        vec![tab_id.clone()],
        now,
    );
    group.name = name.to_owned();
    group.pinned = true;
    let mut next = s.clone();
    Arc::make_mut(&mut next.tabs).insert(tab_id.clone(), Arc::new(tab));
    let mut groups = (*next.groups).clone();
    groups.insert(group_id.clone(), Arc::new(group));
    let groups = ardia_state::groups::nest_groups(&groups);
    let pinned_area = ardia_state::groups::pinned_group_members(&s.groups);
    let mut ids_order = w.tab_ids.clone();
    let at = w.tab_ids.iter().enumerate().fold(0, |last, (i, t)| {
        if s.tabs.get(t).is_some_and(|t| t.pin.is_some()) || pinned_area.contains(t) {
            i + 1
        } else {
            last
        }
    });
    ids_order.insert(at.min(ids_order.len()), tab_id);
    let arranged = ardia_state::state::order_sections(&ids_order, &next.tabs, &groups);
    let mut groups = groups;
    ardia_state::groups::sync_group_order(&mut groups, window, &arranged);
    let mut w = (**w).clone();
    w.tab_ids = arranged;
    Arc::make_mut(&mut next.windows).insert(window.clone(), Arc::new(w));
    next.groups = Arc::new(groups);
    Some((next, group_id))
}
