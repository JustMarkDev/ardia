#![deny(unsafe_code)]
#![warn(clippy::pedantic)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::module_name_repetitions
)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod bookmarks;
pub mod db;
pub mod downloads;
pub mod error;
pub mod hidden_elements;
pub mod history;
pub mod ids;
pub mod legacy;
pub mod navigation;
pub mod outbox;
pub mod reading_list;
pub mod rows;
pub mod schema;
pub mod settings;
mod store_groups;
mod store_library;
mod store_sites;
mod store_tabs;
pub mod tab_groups;
pub mod tabs;
mod writer;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64};

use parking_lot::{Mutex, RwLock};

use ardia_omnibox::safety::{is_clean_id, is_clean_url};

pub use crate::db::{DATABASE_FILE, Database, set_aside_damaged};
pub use crate::error::{StoreError, StoreResult};
pub use crate::settings::{SettingKey, SettingValue};
pub use crate::tabs::{
    AutoArchiveInterval, Delta, IncomingTab, OpenRequest, SharedTab, Tab, TabOrigin, TabPatch,
    TabSpaces, TabsData,
};

pub const LONGEST_TAB_STATE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum StoreEvent {
    TabsChanged {
        revision: u64,
        change: Option<Box<TabsOutcome>>,
    },
    HistoryChanged {
        change: history::HistoryChange,
    },
    BookmarksChanged,
    DownloadsChanged {
        change: downloads::DownloadsChange,
    },
    SettingsChanged {
        keys: Vec<SettingKey>,
    },
    Problem {
        error: StoreError,
    },
}

pub type Listener = Arc<dyn Fn(StoreEvent) + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum TabAction {
    Open {
        request: OpenRequest,
    },
    Select {
        id: Option<String>,
    },
    Update {
        id: String,
        patch: TabPatch,
    },
    Close {
        id: String,
    },
    Archive {
        ids: Vec<String>,
        undoable: bool,
    },
    ClosePrivate {
        ids: Vec<String>,
    },
    CloseAllPrivate,
    CloseAll,
    ForgetAll,
    ReopenLastClosed,
    RestoreArchived {
        id: String,
    },
    DeleteArchived {
        ids: Vec<String>,
    },
    ClearArchive,
    MoveToSpace {
        id: String,
        space_id: Option<String>,
    },
    MoveTabsToSpace {
        ids: Vec<String>,
        space_id: Option<String>,
    },
    Move {
        id: String,
        before: Option<String>,
    },
    RunAutoArchive {
        interval: AutoArchiveInterval,
        in_use: Vec<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabsOutcome {
    pub revision: u64,
    pub delta: Delta,
    pub opened: Option<Tab>,
    pub reopened: Vec<String>,
    pub selected_id: Option<String>,
    pub archived_count: u64,
    pub can_reopen: bool,
    pub spaces: Option<TabSpaces>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabsSnapshot {
    pub revision: u64,
    pub open: Vec<Tab>,
    pub privates: Vec<Tab>,
    pub selected_id: Option<String>,
    pub archived_count: u64,
    pub can_reopen: bool,
    pub spaces: TabSpaces,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabsDeck {
    pub revision: u64,
    pub order: Vec<Tab>,
    pub stack: Vec<String>,
    pub selected_id: Option<String>,
    pub can_reopen: bool,
    pub spaces: TabSpaces,
    pub archived_count: u64,
}

pub struct Store {
    db: Database,
    data_dir: PathBuf,
    tabs: RwLock<TabsData>,
    groups: RwLock<tab_groups::GroupsData>,
    groups_revision: AtomicU64,
    settings: RwLock<settings::Settings>,
    revision: AtomicU64,
    next_visit_id: AtomicI64,
    commits: Mutex<navigation::Commits>,
    listener: Listener,
}

fn check_id(id: &str) -> StoreResult<()> {
    if is_clean_id(id) {
        Ok(())
    } else {
        Err(StoreError::Invalid("id"))
    }
}

fn check_url(url: &str) -> StoreResult<()> {
    if !url.is_empty() && is_clean_url(url) {
        Ok(())
    } else {
        Err(StoreError::Invalid("url"))
    }
}

impl Store {
    pub fn open(data_dir: &Path, quick_check: bool, listener: Listener) -> StoreResult<Self> {
        let path = data_dir.join(DATABASE_FILE);
        let problem_listener = Arc::clone(&listener);
        let on_error: Arc<dyn Fn(&StoreError) + Send + Sync> =
            Arc::new(move |error: &StoreError| {
                problem_listener(StoreEvent::Problem {
                    error: error.clone(),
                });
            });
        let db = Database::open(&path, quick_check, on_error)?;
        let groups = db.read(tab_groups::load)?;
        let (open, archived, received, max_visit_id, loaded) = db.read(|conn| {
            Ok((
                rows::open_tabs(conn)?,
                rows::archived_count(conn)?,
                rows::received_receipts(conn)?,
                history::max_id(conn)?,
                settings::load(conn)?,
            ))
        })?;
        let now = now_ms();
        db.writer().enqueue(move |tx| {
            downloads::interrupt_running(tx, now)?;
            tab_groups::prune_stored(tx)?;
            Ok(())
        })?;
        let mut tabs_data = TabsData::launch(open, archived);
        tabs_data.received_keys.extend(received);
        Ok(Self {
            db,
            data_dir: data_dir.to_path_buf(),
            tabs: RwLock::new(tabs_data),
            groups: RwLock::new(groups),
            groups_revision: AtomicU64::new(1),
            settings: RwLock::new(loaded),
            revision: AtomicU64::new(1),
            next_visit_id: AtomicI64::new(max_visit_id),
            commits: Mutex::new(navigation::Commits::default()),
            listener,
        })
    }

    pub fn with_tabs<R>(&self, f: impl FnOnce(&TabsData) -> R) -> R {
        f(&self.tabs.read())
    }

    #[must_use]
    pub fn database(&self) -> &Database {
        &self.db
    }

    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn emit(&self, event: StoreEvent) {
        (self.listener)(event);
    }

    pub fn checkpoint(&self) -> StoreResult<()> {
        self.db.checkpoint()
    }

    pub fn flush(&self) -> StoreResult<()> {
        self.db.writer().flush()
    }

    pub fn trim_memory(&self) {
        self.db.trim_memory();
    }

    pub fn close(&self) -> StoreResult<()> {
        self.db.close()
    }
}

#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
