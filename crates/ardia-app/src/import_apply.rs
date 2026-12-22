use std::collections::HashSet;

use ardia_state::ProfileId;
use ardia_state::air_traffic::{LinkCondition, OpenAs, Rule, Target};
use ardia_state::duplicate_tabs::{PageKey, same_page_key};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::import_readers::arc_extras::{
    self, Archive, Destination, DestinationKind, Match, Routing,
};
use crate::import_readers::{ImportedFavicon, ImportedTab, PinNode, SPLIT_ROLE, SpaceSuggestion};
use crate::import_run::{IncomingTab, profile_color_for};

pub struct PlannedSpace {
    pub space: SpaceSuggestion,
    pub partition: usize,
}

pub struct SidebarPlan {
    pub spaces: Vec<PlannedSpace>,
    pub data_partition: usize,
    pub favorites: Vec<Vec<ImportedTab>>,
    pub shares_top_apps: bool,
}

pub fn plan_sidebar(
    zen: bool,
    spaces: Vec<SpaceSuggestion>,
    favorites: Vec<ImportedTab>,
    separate_essentials: Option<bool>,
    every_container: &[i64],
) -> SidebarPlan {
    if !zen {
        return SidebarPlan {
            spaces: spaces
                .into_iter()
                .map(|space| PlannedSpace {
                    space,
                    partition: 0,
                })
                .collect(),
            data_partition: 0,
            favorites: vec![favorites],
            shares_top_apps: false,
        };
    }
    let container_of = |c: Option<i64>| c.unwrap_or(0);
    let essentials_alone = spaces.is_empty();
    let mut containers: Vec<i64> = Vec::new();
    let mut planned: Vec<PlannedSpace> = spaces
        .into_iter()
        .map(|space| {
            let c = container_of(space.container);
            if !containers.contains(&c) {
                containers.push(c);
            }
            let partition = containers.iter().position(|x| *x == c).unwrap_or(0);
            PlannedSpace { space, partition }
        })
        .collect();
    if containers.is_empty() {
        containers.push(0);
    }
    let data_partition = containers.iter().position(|c| *c == 0).unwrap_or(0);
    if let Some(head) = planned.iter().position(|p| p.partition == data_partition)
        && head > 0
    {
        let moved = planned.remove(head);
        planned.insert(0, moved);
    }
    let mut lists: Vec<Vec<ImportedTab>> = vec![Vec::new(); containers.len().max(1)];
    for tab in favorites {
        if essentials_alone {
            lists[data_partition].push(tab);
            continue;
        }
        if separate_essentials == Some(false) {
            for list in &mut lists {
                list.push(tab.clone());
            }
            continue;
        }
        let c = container_of(tab.container);
        match containers.iter().position(|x| *x == c) {
            Some(own) => lists[own].push(tab),
            None if !every_container.contains(&c) => lists[data_partition].push(tab),
            None => {}
        }
    }
    SidebarPlan {
        spaces: planned,
        data_partition,
        favorites: lists,
        shares_top_apps: true,
    }
}

pub fn with_arc_glyph(mut space: SpaceSuggestion) -> (SpaceSuggestion, bool) {
    if space.emoji.as_deref().is_none_or(str::is_empty)
        && let Some(icon) = space.icon.as_deref().filter(|i| !i.is_empty())
    {
        space.emoji = Some(arc_extras::glyph_emoji(icon).to_owned());
        return (space, true);
    }
    (space, false)
}

pub fn arc_rule_id(id: &str) -> Option<String> {
    (!id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then(|| format!("arc-{id}"))
}

pub struct ArcHomes<'a> {
    pub spaces: &'a std::collections::HashMap<String, ProfileId>,
    pub named: &'a dyn Fn(&str) -> Option<ProfileId>,
    pub fallback: ProfileId,
}

fn home_of(
    space_id: Option<&str>,
    space_name: Option<&str>,
    homes: &ArcHomes<'_>,
) -> Option<ProfileId> {
    space_id
        .and_then(|id| homes.spaces.get(id).cloned())
        .or_else(|| space_name.and_then(|n| (homes.named)(n)))
}

fn link_target(to: &Destination, homes: &ArcHomes<'_>) -> Option<Target> {
    if to.kind == DestinationKind::MostRecent {
        return Some(Target {
            profile_id: None,
            open: OpenAs::Tab,
            group_key: None,
        });
    }
    let open = if to.kind == DestinationKind::LittleArc {
        OpenAs::LittleArdia
    } else {
        OpenAs::Tab
    };
    if to.space_id.is_none() {
        return (to.kind == DestinationKind::LittleArc).then_some(Target {
            profile_id: None,
            open,
            group_key: None,
        });
    }
    let home = home_of(to.space_id.as_deref(), to.space_name.as_deref(), homes)?;
    Some(Target {
        profile_id: Some(home),
        open,
        group_key: None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingOutcome {
    #[default]
    None,
    Applied,
    Kept,
    Unresolved,
    Same,
}

#[derive(Debug, Default)]
pub struct RoutingImported {
    pub rules: usize,
    pub already: usize,
    pub skipped: usize,
    pub fallback: SettingOutcome,
}

#[derive(Debug, Default)]
pub struct ArchiveImported {
    pub tabs: usize,
    pub already: usize,
    pub over_quota: usize,
    pub unresolved: usize,
    pub dropped: usize,
    pub clean_up: SettingOutcome,
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub fn arc_notes(
    routed: Option<&RoutingImported>,
    archived: Option<&ArchiveImported>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(r) = routed.filter(|r| r.skipped > 0) {
        notes.push(format!(
            "{} from Arc stayed behind: {} have an exact match in Ardia.",
            plural(r.skipped, "Air Traffic Control rule"),
            if r.skipped == 1 {
                "its space or condition doesn't"
            } else {
                "their spaces or conditions don't"
            }
        ));
    }
    if routed.is_some_and(|r| r.fallback == SettingOutcome::Kept) {
        notes.push("Arc's choice for links from other apps wasn't imported, because you've already chosen where they open.".into());
    }
    if routed.is_some_and(|r| r.fallback == SettingOutcome::Unresolved) {
        notes.push("Arc's choice for links from other apps wasn't imported: the space it named didn't come over.".into());
    }
    if let Some(a) = archived {
        if a.over_quota > 0 {
            notes.push(format!(
                "{} stayed in Arc: Recently Cleaned keeps the newest {} for a week.",
                plural(a.over_quota, "archived tab"),
                ardia_state::closed::MAX_CLEANED
            ));
        }
        if a.unresolved > 0 {
            notes.push(format!(
                "{} from spaces that didn't come over stayed in Arc.",
                plural(a.unresolved, "archived tab")
            ));
        }
        if a.dropped > 0 {
            notes.push(format!(
                "{} {} read: Ardia reads Arc's newest 1,500.",
                plural(a.dropped, "older archived tab"),
                if a.dropped == 1 { "wasn't" } else { "weren't" }
            ));
        }
        if a.clean_up == SettingOutcome::Kept {
            notes.push("Arc's archive timing wasn't imported, because you've already set when Ardia cleans up tabs.".into());
        }
    }
    notes
}

fn condition(rule: &arc_extras::LinkRule) -> Option<LinkCondition> {
    let equals = rule.matching == Match::Equals;
    if ardia_state::air_traffic::link_text_problem(equals, &rule.text).is_some() {
        return None;
    }
    Some(if equals {
        LinkCondition::Equals(rule.text.clone())
    } else {
        LinkCondition::Contains(rule.text.clone())
    })
}

impl AppCoordinator {
    fn setting_set(&self, key: &str) -> bool {
        let state = self.store.snapshot();
        let default = ardia_state::settings::Settings::default();
        state.settings_meta.chosen_here(key) || state.settings.get(key) != default.get(key)
    }

    fn settle_setting(&self, key: &str, value: serde_json::Value) -> SettingOutcome {
        if self.store.snapshot().settings.get(key) == Some(value.clone()) {
            return SettingOutcome::Same;
        }
        if self.setting_set(key) {
            return SettingOutcome::Kept;
        }
        let applied = self
            .dispatch_quietly(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, value),
                from_sync: false,
            })
            .is_some();
        if applied {
            SettingOutcome::Applied
        } else {
            SettingOutcome::Kept
        }
    }

    pub(crate) fn import_arc_routing(
        &self,
        routing: &Routing,
        homes: &ArcHomes<'_>,
    ) -> RoutingImported {
        let mut out = RoutingImported {
            skipped: routing.skipped,
            ..RoutingImported::default()
        };
        let mut config = (*self.store.snapshot().air_traffic).clone();
        for rule in &routing.rules {
            let (Some(id), Some(when), Some(target)) = (
                arc_rule_id(&rule.id),
                condition(rule),
                link_target(&rule.to, homes),
            ) else {
                out.skipped += 1;
                continue;
            };
            match config.add(Rule {
                id: ardia_state::RuleId::new(&id),
                enabled: true,
                from: None,
                when,
                target,
            }) {
                Ok(()) => out.rules += 1,
                Err("exists") => out.already += 1,
                Err(_) => out.skipped += 1,
            }
        }
        out.fallback = match routing.fallback.as_ref() {
            None => SettingOutcome::None,
            Some(to) if to.kind == DestinationKind::LittleArc && to.space_id.is_none() => {
                SettingOutcome::None
            }
            Some(to) => match link_target(to, homes) {
                None => SettingOutcome::Unresolved,
                Some(target) => {
                    let usual = target.profile_id.is_none() && target.open == OpenAs::Tab;
                    let little_now = self
                        .store
                        .snapshot()
                        .settings
                        .get("openLinksInLittleArdia")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    if (usual && !little_now)
                        || (!usual && config.fallback.as_ref() == Some(&target))
                    {
                        SettingOutcome::Same
                    } else if config.fallback_chosen || self.setting_set("openLinksInLittleArdia") {
                        SettingOutcome::Kept
                    } else if usual {
                        self.settle_setting("openLinksInLittleArdia", json!(false))
                    } else {
                        config.fallback = Some(target);
                        SettingOutcome::Applied
                    }
                }
            },
        };
        let _ = self.dispatch_quietly(ardia_state::Action::SetAirTraffic { config });
        out
    }

    pub(crate) fn import_arc_archive(
        &self,
        archive: &Archive,
        homes: &ArcHomes<'_>,
    ) -> ArchiveImported {
        let now = ardia_state::store::now_ms();
        let state = self.store.snapshot();
        let key = |profile: &str, url: &str, at: Option<i64>| {
            format!("{profile}\u{1}{url}\u{1}{}", at.unwrap_or(-1))
        };
        let have: HashSet<String> = state
            .closed
            .cleaned_tabs
            .iter()
            .map(|c| key(c.tab.profile_id.as_str(), &c.tab.url, c.tab.last_active_at))
            .collect();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let mut out = ArchiveImported {
            dropped: archive.dropped,
            ..ArchiveImported::default()
        };
        for tab in &archive.tabs {
            let profile = if tab.space_id.is_some() || tab.space_name.is_some() {
                home_of(tab.space_id.as_deref(), tab.space_name.as_deref(), homes)
            } else {
                Some(homes.fallback.clone())
            };
            let Some(profile) =
                profile.filter(|p| state.profile(p.as_str()).is_some() && !p.is_incognito())
            else {
                out.unresolved += 1;
                continue;
            };
            let k = key(
                profile.as_str(),
                &tab.url,
                ardia_state::json::as_millis(&json!(tab.archived_at)),
            );
            if !seen.insert(k.clone()) {
                continue;
            }
            if entries.len() + out.already >= ardia_state::closed::MAX_CLEANED {
                continue;
            }
            if have.contains(&k) {
                out.already += 1;
                continue;
            }
            let Ok(snapshot) = serde_json::from_value::<ardia_state::tabs::TabSnapshot>(json!({
                "url": tab.url,
                "title": tab.title,
                "customTitle": tab.custom_title,
                "profileId": profile.as_str(),
                "lastActiveAt": tab.archived_at,
            })) else {
                continue;
            };
            let Ok(entry) = serde_json::from_value::<ardia_state::closed::ClosedTab>(json!({
                "kind": "tab",
                "id": self.store.ids().entry("ct").to_string(),
                "tab": snapshot,
                "windowId": "",
                "index": 0,
                "closedAt": now.saturating_sub(seen.len() as i64),
            })) else {
                continue;
            };
            entries.push(entry);
        }
        entries.reverse();
        let added = entries.len();
        if added > 0 {
            let mut next = (*self.store.snapshot()).clone();
            let mut closed = (*next.closed).clone();
            let mut cleaned = closed.cleaned_tabs.clone();
            cleaned.extend(entries);
            cleaned.sort_by_key(|c| c.closed_at);
            let over = cleaned
                .len()
                .saturating_sub(ardia_state::closed::MAX_CLEANED);
            cleaned.drain(..over);
            closed.cleaned_tabs = cleaned;
            next.closed = std::sync::Arc::new(closed);
            self.store.replace(next);
        }
        out.tabs = added;
        out.over_quota = seen.len().saturating_sub(added + out.already);
        out.clean_up = match archive.clean_up_after_minutes {
            None => SettingOutcome::None,
            Some(minutes) => self.settle_setting("cleanUpInactiveTabsAfterMinutes", json!(minutes)),
        };
        out
    }

    pub(crate) fn import_favicons(
        &self,
        profile: &ProfileId,
        favicons: &[ImportedFavicon],
        urls: &[String],
    ) {
        if favicons.is_empty() || urls.is_empty() || profile.is_incognito() {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let Some(dir) = self.service_profile_dir(profile) else {
            return;
        };
        let page = |u: &str| u.split('#').next().unwrap_or(u).to_owned();
        let wanted: HashSet<String> = urls.iter().map(|u| page(u)).collect();
        let mut stored = HashSet::new();
        let replies: Vec<_> = favicons
            .iter()
            .filter(|f| wanted.contains(&page(&f.page)) && stored.insert(page(&f.page)))
            .map(|f| {
                ardia_engine::Services::new(engine.as_ref(), &dir).call(
                    "ac_favicons_set",
                    json!({ "page": page(&f.page), "icon": f.icon, "png": f.png }),
                )
            })
            .collect();
        if replies.is_empty() {
            return;
        }
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn(async move {
            let mut stored = 0;
            for reply in replies {
                if reply
                    .await
                    .is_ok_and(|answer| answer.get("stored").and_then(Value::as_bool) == Some(true))
                {
                    stored += 1;
                }
            }
            ardia_telemetry::counts::add_for(consent.as_ref(), "import_favicons_stored", stored);
        });
    }

    pub(crate) fn adopt_space_identity(
        &self,
        profile: &ProfileId,
        space: &SpaceSuggestion,
    ) -> bool {
        let state = self.store.snapshot();
        let Some(found) = state.profile(profile.as_str()) else {
            return false;
        };
        let starter = ardia_state::profiles::Profile::default_profile();
        let name = space.name.trim();
        let untouched = found.id == starter.id
            && found.name == starter.name
            && found.color == starter.color
            && found.icon.is_none()
            && found.theme.is_none();
        if !untouched || name.is_empty() || state.profile_order.len() != 1 {
            return false;
        }
        self.dispatch_quietly(ardia_state::Action::UpdateProfile {
            profile: profile.clone(),
            patch: ardia_state::ProfilePatch {
                name: Some(name.to_owned()),
                icon: Some(space.emoji.clone()),
                color: space.color.as_deref().and_then(profile_color_for),
                ..ardia_state::ProfilePatch::default()
            },
        })
        .is_some()
    }

    pub(crate) fn apply_arc_theme(&self, profile: &ProfileId, theme: Option<&str>) {
        let Some(theme) = theme.and_then(arc_extras::parse_theme) else {
            return;
        };
        let _ = self.dispatch_quietly(ardia_state::Action::UpdateProfile {
            profile: profile.clone(),
            patch: ardia_state::ProfilePatch {
                theme: Some(Some(std::sync::Arc::new(theme))),
                ..ardia_state::ProfilePatch::default()
            },
        });
    }

    #[cfg(test)]
    pub(crate) fn import_folder_tree(
        &self,
        profile: &ProfileId,
        folder: &PinNode,
        pinned: bool,
        skipped: &mut usize,
    ) -> (usize, usize) {
        let (tabs, groups, _) =
            self.import_folder_tree_after(profile, folder, pinned, skipped, None);
        (tabs, groups)
    }

    pub(crate) fn import_folder_tree_after(
        &self,
        profile: &ProfileId,
        folder: &PinNode,
        pinned: bool,
        skipped: &mut usize,
        after: Option<&ardia_state::TabId>,
    ) -> (usize, usize, Option<ardia_state::TabId>) {
        struct FolderWalk<'a> {
            tabs: Vec<IncomingTab>,
            skipped: usize,
            folders: Vec<(&'a PinNode, std::ops::Range<usize>)>,
            seen_pages: HashSet<PageKey<'a>>,
        }
        fn walk<'a>(ctx: &mut FolderWalk<'a>, node: &'a PinNode, depth: usize) {
            if depth > 64 {
                return;
            }
            let at = ctx.folders.len();
            ctx.folders.push((node, ctx.tabs.len()..ctx.tabs.len()));
            for (index, child) in node.children.iter().enumerate() {
                let take = |ctx: &mut FolderWalk<'_>, tab: IncomingTab| {
                    if ctx.tabs.len() >= ardia_ui::bookmarks_bar::groups::MAX_DRAFT_LINKS {
                        ctx.skipped += 1;
                    } else {
                        ctx.tabs.push(tab);
                    }
                };
                match (&child.url, child.role.as_deref()) {
                    (Some(url), _) => {
                        let mut tab = IncomingTab::from_pin(child, None);
                        tab.pin = None;
                        if ctx.seen_pages.insert(same_page_key(url)) {
                            take(ctx, tab);
                        }
                    }
                    (None, Some(SPLIT_ROLE)) => {
                        let panes: Vec<&PinNode> = child
                            .children
                            .iter()
                            .filter(|c| {
                                c.url
                                    .as_deref()
                                    .is_some_and(crate::import_readers::is_web_url)
                            })
                            .collect();
                        if panes.len() >= 2
                            && panes.iter().all(|p| {
                                p.url
                                    .as_deref()
                                    .is_some_and(|u| ctx.seen_pages.contains(&same_page_key(u)))
                            })
                        {
                            continue;
                        }
                        for pane in panes {
                            let mut tab =
                                IncomingTab::from_pin(pane, Some(format!("folder-{at}-{index}")));
                            tab.pin = None;
                            if let Some(url) = pane.url.as_deref() {
                                ctx.seen_pages.insert(same_page_key(url));
                            }
                            take(ctx, tab);
                        }
                    }
                    (None, role) if role.is_some_and(|r| r.starts_with("live")) => {}
                    (None, _) => walk(ctx, child, depth + 1),
                }
            }
            ctx.folders[at].1.end = ctx.tabs.len();
        }
        let mut ctx = FolderWalk {
            tabs: Vec::new(),
            skipped: 0,
            folders: Vec::new(),
            seen_pages: HashSet::new(),
        };
        walk(&mut ctx, folder, 0);
        *skipped += ctx.skipped;
        let usable = self.usable_import_tabs(profile, &ctx.tabs, pinned);
        if usable.is_empty() {
            return (0, 0, None);
        }
        let Some(window) = self.window_for_tabs(profile, usable.len()) else {
            return (0, 0, None);
        };
        let mut groups = 0;
        let tabs = self.insert_import_tabs(profile, window, usable, None, after, |tx, made| {
            for (node, range) in ctx.folders {
                let start = made.partition_point(|(i, _)| *i < range.start);
                let end = made.partition_point(|(i, _)| *i < range.end);
                if start == end {
                    continue;
                }
                let tabs = made[start..end].iter().map(|(_, id)| id.clone()).collect();
                let group = tx
                    .run_batch_action(ardia_state::Action::GroupTabs {
                        tabs,
                        name: node.title.clone(),
                        pinned,
                    })?
                    .group
                    .clone()
                    .ok_or(ardia_state::ActionError::Invalid("import created no group"))?;
                tx.run_batch_action(ardia_state::Action::UpdateGroup {
                    group,
                    patch: ardia_state::GroupPatch {
                        collapsed: Some(true),
                        icon: node.icon.clone().map(Some),
                        color: node
                            .color
                            .as_deref()
                            .and_then(ardia_state::groups::GroupColor::from_key)
                            .map(Some),
                        ..Default::default()
                    },
                })?;
                groups += 1;
            }
            Ok(())
        });
        if tabs.is_empty() {
            return (0, 0, None);
        }
        (tabs.len(), groups, tabs.last().map(|(_, id)| id.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: &str, container: Option<i64>) -> SpaceSuggestion {
        SpaceSuggestion {
            id: id.into(),
            name: id.into(),
            container,
            ..SpaceSuggestion::default()
        }
    }

    fn tab(url: &str, container: Option<i64>) -> ImportedTab {
        ImportedTab {
            url: url.into(),
            pinned: true,
            container,
            ..ImportedTab::default()
        }
    }

    #[test]
    fn zen_spaces_split_by_container_and_keep_their_essentials() {
        let plan = plan_sidebar(
            true,
            vec![
                space("work", Some(2)),
                space("home", None),
                space("side", None),
                space("bank", Some(3)),
            ],
            vec![
                tab("https://mail/", None),
                tab("https://chat/", Some(2)),
                tab("https://ledger/", Some(3)),
            ],
            Some(true),
            &[2, 0, 0, 3],
        );
        assert_eq!(
            plan.spaces
                .iter()
                .map(|p| (p.space.id.as_str(), p.partition))
                .collect::<Vec<_>>(),
            vec![("home", 1), ("work", 0), ("side", 1), ("bank", 2)]
        );
        assert_eq!(plan.data_partition, 1);
        assert_eq!(plan.favorites[1].len(), 1);
        assert_eq!(plan.favorites[0][0].url, "https://chat/");
        assert!(plan.shares_top_apps);
        let shared = plan_sidebar(
            true,
            vec![space("a", None), space("b", Some(1))],
            vec![tab("https://x/", Some(1))],
            Some(false),
            &[0, 1],
        );
        assert!(shared.favorites.iter().all(|f| f.len() == 1));
        let arc = plan_sidebar(
            false,
            vec![space("a", None), space("b", None)],
            vec![],
            None,
            &[],
        );
        assert!(arc.spaces.iter().all(|p| p.partition == 0) && !arc.shares_top_apps);
    }

    #[test]
    fn essentials_imported_without_spaces_keep_those_of_named_containers() {
        let plan = plan_sidebar(
            true,
            Vec::new(),
            vec![tab("https://mail/", None), tab("https://chat/", Some(2))],
            Some(true),
            &[0, 2],
        );
        assert_eq!(
            plan.favorites[plan.data_partition]
                .iter()
                .map(|t| t.url.as_str())
                .collect::<Vec<_>>(),
            vec!["https://mail/", "https://chat/"]
        );
    }

    #[test]
    fn arc_glyphs_become_emoji_and_rule_ids_are_checked() {
        let mut s = space("a", None);
        s.icon = Some("star".into());
        let (glyphed, changed) = with_arc_glyph(s);
        assert!(changed);
        assert_eq!(glyphed.emoji.as_deref(), Some("⭐"));
        assert_eq!(arc_rule_id("R-336f7a96").as_deref(), Some("arc-R-336f7a96"));
        assert!(arc_rule_id("bad id").is_none());
    }
}
