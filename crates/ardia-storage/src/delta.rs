use crate::mailbox::{Effect, Footprint};
use crate::snapshot::{Snapshot, Table};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub body: Value,
}

impl Record {
    pub fn new(id: impl Into<String>, body: Value) -> Record {
        Record {
            id: id.into(),
            body,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LooseTable {
    Profiles,
    Splits,
}

impl LooseTable {
    pub fn table(self) -> Table {
        match self {
            LooseTable::Profiles => Table::Profiles,
            LooseTable::Splits => Table::Splits,
        }
    }

    fn class(self) -> Class {
        match self {
            LooseTable::Profiles => Class::Profile,
            LooseTable::Splits => Class::Split,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MetaKey(String);

impl MetaKey {
    pub fn new(name: impl Into<String>) -> Option<MetaKey> {
        let name = name.into();
        Table::from_name(&name).is_none().then_some(MetaKey(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delta {
    UpsertTab(Record),
    RemoveTab {
        id: String,
    },
    MoveTab {
        id: String,
        window: String,
        index: usize,
    },
    UpsertGroup(Record),
    MoveGroupToWindow {
        group: String,
        window: String,
    },
    RemoveGroup {
        id: String,
    },
    UpdateWindow(Record),
    RemoveWindow {
        id: String,
    },
    UpsertRow {
        table: LooseTable,
        record: Record,
    },
    RemoveRow {
        table: LooseTable,
        id: String,
    },
    SetMeta {
        key: MetaKey,
        value: Option<Value>,
    },
    FullCheckpoint(Box<Snapshot>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Tab,
    Window,
    Group,
    Profile,
    Split,
    Meta,
}

impl Class {
    const fn index(self) -> usize {
        match self {
            Class::Tab => 0,
            Class::Window => 1,
            Class::Group => 2,
            Class::Profile => 3,
            Class::Split => 4,
            Class::Meta => 5,
        }
    }
}

const LISTS: &[usize] = &[
    Class::Window.index(),
    Class::Group.index(),
    Class::Split.index(),
];
const MEMBERSHIP: &[usize] = &[
    Class::Tab.index(),
    Class::Window.index(),
    Class::Group.index(),
    Class::Split.index(),
];

impl Footprint for Delta {
    type Resource = (Class, String);

    fn class_of(resource: &Self::Resource) -> usize {
        resource.0.index()
    }

    fn classes() -> usize {
        6
    }

    fn effect(&self) -> Effect<Self::Resource> {
        let key = |class: Class, id: &str| (class, id.to_owned());
        match self {
            Delta::UpsertTab(record) => Effect::upsert(key(Class::Tab, &record.id)),
            Delta::RemoveTab { id } => Effect::remove(key(Class::Tab, id), LISTS),
            Delta::MoveTab { id, .. } => Effect::edit(Some(key(Class::Tab, id)), LISTS),
            Delta::UpsertGroup(record) => Effect::upsert(key(Class::Group, &record.id)),
            Delta::MoveGroupToWindow { .. } => Effect::edit(None, MEMBERSHIP),
            Delta::RemoveGroup { id } => Effect::remove(key(Class::Group, id), &[]),
            Delta::UpdateWindow(record) => Effect::upsert(key(Class::Window, &record.id)),
            Delta::RemoveWindow { id } => Effect::remove(key(Class::Window, id), &[]),
            Delta::UpsertRow { table, record } => Effect::upsert(key(table.class(), &record.id)),
            Delta::RemoveRow { table, id } => Effect::remove(key(table.class(), id), &[]),
            Delta::SetMeta {
                key: name,
                value: Some(_),
            } => Effect::upsert(key(Class::Meta, name.as_str())),
            Delta::SetMeta {
                key: name,
                value: None,
            } => Effect::remove(key(Class::Meta, name.as_str()), &[]),
            Delta::FullCheckpoint(_) => Effect::everything(),
        }
    }
}
