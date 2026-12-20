#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod actor;
pub mod delta;
pub mod error;
pub mod layout;
mod lists;
pub mod mailbox;
pub mod migrate;
mod platform;
pub mod recovery;
mod schema;
pub mod search;
pub mod snapshot;
pub mod split_panes;
pub mod store;
pub mod tiers;

#[cfg(kani)]
mod proofs;

pub use actor::{ActorStats, SendError, ShutdownReport, StorageActor};
pub use delta::{Delta, LooseTable, MetaKey, Record};
pub use error::{Result, StorageError};
pub use migrate::{Flow, OpenReport, Opened, Source, open_session_store, open_session_store_with};
pub use platform::Priority;
pub use recovery::MigrationStep;
pub use schema::SCHEMA_VERSION;
pub use search::{SearchHit, SearchIndex, Visit};
pub use snapshot::{Row, Shape, Slot, SlotKind, Snapshot, Table};
pub use store::{ApplyReport, BOOT_META, BootSlice, Hydration, Pragmas, Store};
pub use tiers::BootTarget;
