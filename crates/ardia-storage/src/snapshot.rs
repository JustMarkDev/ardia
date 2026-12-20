use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

pub const IMPLICIT_SLOT_BASE: i64 = 1 << 39;
pub const CREATED_BASE: i64 = 1 << 40;

pub fn created_position(origin: u64) -> i64 {
    i64::try_from(origin)
        .unwrap_or(i64::MAX - CREATED_BASE)
        .min(i64::MAX - CREATED_BASE)
        + CREATED_BASE
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    Profiles,
    Windows,
    Tabs,
    Groups,
    Splits,
}

impl Table {
    pub const ALL: [Table; 5] = [
        Table::Profiles,
        Table::Windows,
        Table::Tabs,
        Table::Groups,
        Table::Splits,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Table::Profiles => "profiles",
            Table::Windows => "windows",
            Table::Tabs => "tabs",
            Table::Groups => "groups",
            Table::Splits => "splits",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Table::Profiles => 0,
            Table::Windows => 1,
            Table::Tabs => 2,
            Table::Groups => 3,
            Table::Splits => 4,
        }
    }

    pub fn from_name(name: &str) -> Option<Table> {
        Table::ALL.into_iter().find(|t| t.name() == name)
    }

    pub fn placed(self) -> bool {
        matches!(self, Table::Tabs | Table::Groups | Table::Splits)
    }

    pub fn profiled(self) -> bool {
        !matches!(self, Table::Profiles)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Array,
    Object,
}

impl Shape {
    pub fn code(self) -> &'static str {
        match self {
            Shape::Array => "array",
            Shape::Object => "object",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Meta,
    Rows(Table, Shape),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: String,
    pub position: i64,
    pub kind: SlotKind,
    pub explicit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub position: i64,
    pub body: Value,
}

impl Row {
    pub fn new(key: impl Into<String>, body: Value) -> Row {
        Row {
            key: key.into(),
            position: 0,
            body,
        }
    }

    pub fn window_id(&self) -> Option<&str> {
        self.body.get("windowId").and_then(Value::as_str)
    }

    pub fn profile_id(&self) -> Option<&str> {
        self.body.get("profileId").and_then(Value::as_str)
    }

    pub fn active_tab(&self) -> Option<&str> {
        let profile = self.profile_id()?;
        self.body.get("activeTabIds")?.get(profile)?.as_str()
    }

    pub fn active_tabs(&self) -> Vec<(String, String)> {
        self.body
            .get("activeTabIds")
            .and_then(Value::as_object)
            .map(|active| {
                active
                    .iter()
                    .filter_map(|(profile, tab)| Some((profile.clone(), tab.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn forget_active_profiles(&mut self, profiles: &[String]) {
        if let Some(Value::Object(active)) = self.body.get_mut("activeTabIds") {
            for profile in profiles {
                active.shift_remove(profile);
            }
        }
    }

    pub fn tab_ids(&self) -> Vec<String> {
        self.body
            .get("tabIds")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_tab_ids(&mut self, ids: &[String]) {
        if let Value::Object(fields) = &mut self.body {
            let list = ids.iter().cloned().map(Value::String).collect();
            fields.insert("tabIds".to_owned(), Value::Array(list));
        }
    }

    pub fn parent_id(&self) -> Option<&str> {
        self.body.get("parentId").and_then(Value::as_str)
    }

    pub fn clear_parent_id(&mut self) {
        if let Value::Object(fields) = &mut self.body {
            fields.shift_remove("parentId");
        }
    }

    pub fn set_window_id(&mut self, window: &str) {
        if let Value::Object(fields) = &mut self.body {
            fields.insert("windowId".to_owned(), Value::String(window.to_owned()));
        }
    }

    pub(crate) fn order(a: &Row, b: &Row) -> Ordering {
        a.position.cmp(&b.position).then_with(|| a.key.cmp(&b.key))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub slots: Vec<Slot>,
    pub meta: BTreeMap<String, Value>,
    pub rows: [Vec<Row>; 5],
}

impl Snapshot {
    pub fn empty() -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.add_implicit_slots();
        snapshot
    }

    pub fn table(&self, table: Table) -> &[Row] {
        &self.rows[table.index()]
    }

    pub fn table_mut(&mut self, table: Table) -> &mut Vec<Row> {
        &mut self.rows[table.index()]
    }

    pub fn from_document(doc: &Map<String, Value>) -> Snapshot {
        let mut snapshot = Snapshot::default();
        for (index, (name, value)) in doc.iter().enumerate() {
            let position = i64::try_from(index).unwrap_or(i64::MAX);
            let rows = Table::from_name(name).and_then(|table| match value {
                Value::Array(items) => Some((table, Shape::Array, array_rows(items))),
                Value::Object(items) => Some((table, Shape::Object, object_rows(items))),
                _ => None,
            });
            match rows {
                Some((table, shape, rows)) => {
                    snapshot.slots.push(Slot {
                        name: name.clone(),
                        position,
                        kind: SlotKind::Rows(table, shape),
                        explicit: true,
                    });
                    *snapshot.table_mut(table) = rows;
                }
                None => {
                    snapshot.slots.push(Slot {
                        name: name.clone(),
                        position,
                        kind: SlotKind::Meta,
                        explicit: true,
                    });
                    snapshot.meta.insert(name.clone(), value.clone());
                }
            }
        }
        snapshot.add_implicit_slots();
        snapshot
    }

    pub fn to_document(&self) -> Map<String, Value> {
        let mut slots: Vec<&Slot> = self.slots.iter().collect();
        slots.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut doc = Map::new();
        for slot in slots {
            let shadowed = Table::from_name(&slot.name)
                .filter(|table| slot.kind == SlotKind::Meta && !self.table(*table).is_empty());
            match (slot.kind, shadowed) {
                (SlotKind::Meta, Some(table)) => {
                    doc.insert(slot.name.clone(), self.rows_value(table, Shape::Array));
                }
                (SlotKind::Meta, None) => {
                    if let Some(value) = self.meta.get(&slot.name) {
                        doc.insert(slot.name.clone(), value.clone());
                    }
                }
                (SlotKind::Rows(table, shape), _) => {
                    if slot.explicit || !self.table(table).is_empty() {
                        doc.insert(slot.name.clone(), self.rows_value(table, shape));
                    }
                }
            }
        }
        doc
    }

    fn rows_value(&self, table: Table, shape: Shape) -> Value {
        let mut rows: Vec<&Row> = self.table(table).iter().collect();
        rows.sort_by(|a, b| Row::order(a, b));
        match shape {
            Shape::Array => Value::Array(rows.iter().map(|r| r.body.clone()).collect()),
            Shape::Object => Value::Object(
                rows.iter()
                    .map(|r| (r.key.clone(), r.body.clone()))
                    .collect(),
            ),
        }
    }

    pub fn merge(boot: Snapshot, deferred: Snapshot) -> Snapshot {
        let mut slots = boot.slots;
        slots.extend(deferred.slots);
        slots.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut meta = boot.meta;
        meta.extend(deferred.meta);
        let [p, w, t, g, s] = boot.rows;
        let [dp, dw, dt, dg, ds] = deferred.rows;
        let merge = |a, b| crate::tiers::merge_ordered(a, b, Row::order);
        Snapshot {
            slots,
            meta,
            rows: [
                merge(p, dp),
                merge(w, dw),
                merge(t, dt),
                merge(g, dg),
                merge(s, ds),
            ],
        }
    }

    pub fn normalized(mut self) -> Snapshot {
        self.slots.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.name.cmp(&b.name))
        });
        for rows in &mut self.rows {
            rows.sort_by(Row::order);
        }
        self
    }

    pub fn tab_count(&self) -> usize {
        self.table(Table::Tabs).len()
    }

    fn add_implicit_slots(&mut self) {
        for table in Table::ALL {
            let present = self
                .slots
                .iter()
                .any(|slot| matches!(slot.kind, SlotKind::Rows(t, _) if t == table));
            let named = self.slots.iter().any(|slot| slot.name == table.name());
            if !present && !named {
                self.slots.push(Slot {
                    name: table.name().to_owned(),
                    position: IMPLICIT_SLOT_BASE + i64::try_from(table.index()).unwrap_or(0),
                    kind: SlotKind::Rows(table, Shape::Array),
                    explicit: false,
                });
            }
        }
    }
}

fn array_rows(items: &[Value]) -> Vec<Row> {
    let mut seen = HashSet::with_capacity(items.len());
    items
        .iter()
        .enumerate()
        .map(|(index, body)| {
            let position = i64::try_from(index).unwrap_or(i64::MAX);
            let wanted = body
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !seen.contains(*id))
                .map(str::to_owned);
            let key = wanted.unwrap_or_else(|| synthetic_key(position, &seen));
            seen.insert(key.clone());
            Row {
                key,
                position,
                body: body.clone(),
            }
        })
        .collect()
}

fn synthetic_key(position: i64, seen: &HashSet<String>) -> String {
    let mut key = format!("\u{1}{position}");
    while seen.contains(&key) {
        key.push('\u{1}');
    }
    key
}

fn object_rows(items: &Map<String, Value>) -> Vec<Row> {
    items
        .iter()
        .enumerate()
        .map(|(index, (key, body))| Row {
            key: key.clone(),
            position: i64::try_from(index).unwrap_or(i64::MAX),
            body: body.clone(),
        })
        .collect()
}
