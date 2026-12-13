use super::legacy::from_legacy;
use crate::js;
use ardia_sync_merge::{IndexMap, IndexSet, ScopeState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

const MAX_GROUP_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewPinnedTab {
    pub key: String,
    pub title: String,
    pub url: String,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewPinnedTile {
    #[serde(flatten)]
    pub tab: ViewPinnedTab,
    pub folder: Option<Vec<ViewPinnedTab>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewPinnedSection {
    Tab(ViewPinnedTab),
    Group(ViewPinnedGroup),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewPinnedGroup {
    pub key: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub items: Vec<ViewPinnedSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ViewPinned {
    pub tiles: Vec<ViewPinnedTile>,
    pub sections: Vec<ViewPinnedSection>,
}

#[derive(Clone)]
struct Slot {
    key: String,
    pos: String,
    group: bool,
}

struct Member {
    slot: Slot,
    chain: Vec<String>,
}

#[derive(Clone, Copy)]
enum Kid<'a> {
    Group(&'a str),
    Tab(&'a str),
}

fn by_pos_then_key(a: &Slot, z: &Slot) -> Ordering {
    js::order(&a.pos, &z.pos).then_with(|| js::order(&a.key, &z.key))
}

fn present(s: Option<&String>) -> Option<&str> {
    s.map(String::as_str).filter(|s| !s.is_empty())
}

struct Area<'a> {
    pins: IndexMap<String, Value>,
    group_values: HashMap<String, &'a Value>,
    nest_values: HashMap<String, &'a Value>,
    parent: HashMap<String, Option<String>>,
}

impl Area<'_> {
    fn parent_of(&self, id: &str) -> Option<&str> {
        present(self.parent.get(id).and_then(Option::as_ref))
    }

    fn chain_up(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut at = Some(id).filter(|s| !s.is_empty());
        while let Some(g) = at {
            if out.iter().any(|o| o == g) {
                break;
            }
            out.push(g.to_owned());
            at = self.parent_of(g);
        }
        out
    }

    fn tab(&self, key: &str) -> ViewPinnedTab {
        let v = self.pins.get(key).unwrap_or(&Value::Null);
        ViewPinnedTab {
            key: key.to_owned(),
            title: js::non_empty(js::field(v, "t"))
                .unwrap_or_else(|| js::str_or(js::field(v, "ti"), "").to_owned()),
            url: js::str_or(js::field(v, "u"), "").to_owned(),
            icon: js::non_empty(js::field(v, "i")),
        }
    }

    fn look(&self, id: &str) -> &Value {
        let (first, second) = if self.parent_of(id).is_some() {
            (&self.nest_values, &self.group_values)
        } else {
            (&self.group_values, &self.nest_values)
        };
        first
            .get(id)
            .or_else(|| second.get(id))
            .copied()
            .unwrap_or(&Value::Null)
    }

    fn group(&self, id: &str, kids: &HashMap<String, Vec<Kid>>, depth: usize) -> ViewPinnedGroup {
        let look = self.look(id);
        let items = if depth >= MAX_GROUP_DEPTH {
            Vec::new()
        } else {
            kids.get(id)
                .into_iter()
                .flatten()
                .map(|kid| match kid {
                    Kid::Group(g) => ViewPinnedSection::Group(self.group(g, kids, depth + 1)),
                    Kid::Tab(t) => ViewPinnedSection::Tab(self.tab(t)),
                })
                .collect()
        };
        ViewPinnedGroup {
            key: id.to_owned(),
            name: js::str_or(js::field(look, "n"), "").to_owned(),
            icon: js::non_empty(js::field(look, "i")),
            color: js::non_empty(js::field(look, "c")),
            items,
        }
    }
}

fn pos_of(v: Option<&Value>, key: &str) -> String {
    js::as_str(v.and_then(|v| js::field(v, "pos")))
        .map_or_else(|| format!("\u{ffff}{key}"), str::to_owned)
}

fn records<'a>(
    scope: &'a ScopeState,
    prefix: &'a str,
) -> impl Iterator<Item = (&'a String, &'a Value)> + 'a {
    scope
        .records
        .iter()
        .filter(move |(k, r)| k.starts_with(prefix) && !r.v.is_null())
        .map(|(k, r)| (k, &r.v))
}

fn rest<'a>(key: &'a str, prefix: &str) -> &'a str {
    key.get(prefix.len()..).unwrap_or_default()
}

#[expect(
    clippy::too_many_lines,
    reason = "a direct port of pinnedArea, kept in one piece so it can be read against the TypeScript"
)]
pub fn pinned_area(scope: Option<&ScopeState>) -> ViewPinned {
    let Some(scope) = scope else {
        return ViewPinned::default();
    };
    let objects = |prefix: &'static str| {
        records(scope, prefix).filter(|(_, v)| v.is_object() || v.is_array())
    };
    let pins: IndexMap<String, Value> = objects("pin:t:")
        .map(|(k, v)| (rest(k, "pin:t:").to_owned(), from_legacy(v)))
        .collect();
    let group_values: IndexMap<String, &Value> = objects("pin:g:")
        .map(|(k, v)| (rest(k, "pin:g:").to_owned(), v))
        .collect();
    let nest_values: IndexMap<String, &Value> = objects("pinn:g:")
        .map(|(k, v)| (rest(k, "pinn:g:").to_owned(), v))
        .collect();
    let rows: HashSet<String> = records(scope, "pinrow:")
        .filter(|(_, v)| v.as_f64() == Some(1.0))
        .map(|(k, _)| rest(k, "pinrow:").to_owned())
        .collect();
    let order: HashMap<&String, &Value> = records(scope, "pord:g:").collect();
    let all: IndexSet<String> = group_values
        .keys()
        .chain(nest_values.keys())
        .cloned()
        .collect();
    let mut parent: HashMap<String, Option<String>> = HashMap::new();
    for id in &all {
        let p = nest_values
            .get(id)
            .and_then(|v| js::as_str(js::field(v, "p")));
        parent.insert(
            id.clone(),
            p.filter(|p| *p != id && all.contains(*p))
                .map(str::to_owned),
        );
    }
    let mut sorted_all: Vec<&String> = all.iter().collect();
    sorted_all.sort_by(|a, b| js::order(a, b));
    for start in sorted_all {
        let mut path: Vec<String> = Vec::new();
        let mut at = Some(start.clone()).filter(|s| !s.is_empty());
        while let Some(g) = at {
            if let Some(loop_at) = path.iter().position(|p| *p == g) {
                let mut cycle: Vec<&String> = path.iter().skip(loop_at).collect();
                cycle.sort_by(|a, b| js::order(a, b));
                if let Some(first) = cycle.first() {
                    parent.insert((*first).clone(), None);
                }
                break;
            }
            path.push(g.clone());
            at = present(parent.get(&g).and_then(Option::as_ref)).map(str::to_owned);
        }
    }
    let area = Area {
        pins,
        group_values: group_values.into_iter().collect(),
        nest_values: nest_values.into_iter().collect(),
        parent,
    };
    let mut group_of: IndexMap<String, Option<String>> = area
        .pins
        .iter()
        .map(|(key, v)| {
            (
                key.clone(),
                js::as_str(js::field(v, "g"))
                    .filter(|g| all.contains(*g))
                    .map(str::to_owned),
            )
        })
        .collect();
    for (k, v) in records(scope, "pinn:t:") {
        let key = rest(k, "pinn:t:");
        let inner = js::as_str(js::field(v, "g"));
        let Some(g) = present(group_of.get(key).and_then(Option::as_ref)).map(str::to_owned) else {
            continue;
        };
        let Some(inner) = inner.filter(|i| all.contains(*i)) else {
            continue;
        };
        if area.chain_up(inner).last() == area.chain_up(&g).last() {
            group_of.insert(key.to_owned(), Some(inner.to_owned()));
        }
    }
    let standalone = area
        .pins
        .keys()
        .filter(|k| group_of.get(*k).is_some_and(Option::is_none))
        .map(|key| Slot {
            key: key.clone(),
            pos: pos_of(area.pins.get(key), key),
            group: false,
        });
    let roots = all
        .iter()
        .filter(|id| area.parent_of(id).is_none())
        .map(|key| Slot {
            key: key.clone(),
            pos: pos_of(area.group_values.get(key).copied(), key),
            group: true,
        });
    let mut area_slots: Vec<Slot> = standalone.chain(roots).collect();
    area_slots.sort_by(by_pos_then_key);

    let mut members: Vec<Member> = area
        .pins
        .keys()
        .filter_map(|key| {
            let g = present(group_of.get(key).and_then(Option::as_ref))?;
            let mut chain = area.chain_up(g);
            chain.reverse();
            Some(Member {
                slot: Slot {
                    key: key.clone(),
                    pos: pos_of(area.pins.get(key), key),
                    group: false,
                },
                chain,
            })
        })
        .collect();
    members.sort_by(|a, z| by_pos_then_key(&a.slot, &z.slot));
    let mut kids: HashMap<String, Vec<Kid>> = HashMap::new();
    let mut placed: HashSet<&str> = HashSet::new();
    for m in &members {
        for (i, g) in m.chain.iter().enumerate() {
            if i == 0 || !placed.insert(g.as_str()) {
                continue;
            }
            if let Some(up) = i.checked_sub(1).and_then(|p| m.chain.get(p)) {
                kids.entry(up.clone()).or_default().push(Kid::Group(g));
            }
        }
        if let Some(leaf) = m.chain.last() {
            kids.entry(leaf.clone())
                .or_default()
                .push(Kid::Tab(&m.slot.key));
        }
    }

    let mut folder_of: HashMap<String, String> = HashMap::new();
    for (k, v) in records(scope, "tilefold:") {
        if k.starts_with("tilefold:n:") {
            continue;
        }
        if let Some(f) = js::non_empty(js::field(v, "f")) {
            folder_of.insert(rest(k, "tilefold:").to_owned(), f);
        }
    }
    let folder_name = |id: &str| {
        scope
            .records
            .get(&format!("tilefold:n:{id}"))
            .and_then(|r| js::as_str(js::field(&r.v, "n")))
            .unwrap_or_default()
            .to_owned()
    };
    let tile_keys: Vec<&String> = area_slots
        .iter()
        .filter(|s| !s.group && !rows.contains(&s.key))
        .map(|s| &s.key)
        .collect();
    let mut folder_members: HashMap<&String, Vec<&String>> = HashMap::new();
    for key in &tile_keys {
        if let Some(f) = folder_of.get(*key) {
            folder_members.entry(f).or_default().push(key);
        }
    }
    let mut tiles = Vec::new();
    let mut emitted: HashSet<&String> = HashSet::new();
    for key in &tile_keys {
        let f = folder_of.get(*key);
        let in_folder = f
            .and_then(|f| folder_members.get(f))
            .cloned()
            .unwrap_or_default();
        let Some(f) = f.filter(|_| in_folder.len() >= 2) else {
            tiles.push(ViewPinnedTile {
                tab: area.tab(key),
                folder: None,
            });
            continue;
        };
        if !emitted.insert(f) {
            continue;
        }
        let tabs: Vec<ViewPinnedTab> = in_folder.iter().map(|k| area.tab(k)).collect();
        let url = tabs.first().map_or_default(|t| t.url.clone());
        let name = folder_name(f);
        tiles.push(ViewPinnedTile {
            tab: ViewPinnedTab {
                key: format!("tilefold:{f}"),
                title: if name.is_empty() {
                    "Folder".into()
                } else {
                    name
                },
                url,
                icon: None,
            },
            folder: Some(tabs),
        });
    }

    let blocks: Vec<&Slot> = area_slots
        .iter()
        .filter(|s| {
            if s.group {
                kids.get(&s.key).is_some_and(|k| !k.is_empty())
            } else {
                rows.contains(&s.key)
            }
        })
        .collect();
    let row_keys: HashSet<&String> = blocks.iter().filter(|b| !b.group).map(|b| &b.key).collect();
    let anchor_of = |group: &str| -> Option<Option<String>> {
        let v = order.get(&format!("pord:g:{group}"))?;
        Some(js::as_str(js::field(v, "a")).map(str::to_owned))
    };
    let mut ordered: Vec<&Slot> = blocks.clone();
    if blocks
        .iter()
        .any(|b| b.group && anchor_of(&b.key).is_some())
    {
        let mut placed_after: HashMap<Option<String>, Vec<&Slot>> = HashMap::new();
        let mut last: Vec<&Slot> = Vec::new();
        for g in blocks.iter().filter(|b| b.group) {
            match anchor_of(&g.key) {
                Some(None) => placed_after.entry(None).or_default().push(g),
                Some(Some(a)) if row_keys.contains(&a) => {
                    placed_after.entry(Some(a)).or_default().push(g);
                }
                _ => last.push(g),
            }
        }
        ordered = placed_after.remove(&None).unwrap_or_default();
        for r in blocks.iter().filter(|b| !b.group) {
            ordered.push(r);
            ordered.extend(
                placed_after
                    .remove(&Some(r.key.clone()))
                    .unwrap_or_default(),
            );
        }
        ordered.extend(last);
    }
    let sections = ordered
        .into_iter()
        .map(|b| {
            if b.group {
                ViewPinnedSection::Group(area.group(&b.key, &kids, 0))
            } else {
                ViewPinnedSection::Tab(area.tab(&b.key))
            }
        })
        .collect();
    ViewPinned { tiles, sections }
}
