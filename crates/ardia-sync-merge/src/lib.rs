#[cfg(verus_only)]
mod verus_specs;

pub mod apply_batches;
pub mod canon;
pub mod hlc;
pub mod json;
pub mod order;
mod outgoing;
mod rest;
pub mod scope;

pub use ardia_sync_core as sync_core;
pub use canon::{canonical, js_json};
pub use hlc::{Clock, Hlc, MOST_CLOCK_LEAD, format_hlc, hlc_wall};
pub use indexmap::{IndexMap, IndexSet};
pub use order::{assign_positions, folder_children};
pub use scope::{
    Adapter, ApplyRecords, CycleResult, ExtractContext, Extraction, FileKind, FileMeta, Listing,
    LogFile, Op, RecoveryRead, ScopeOptions, ScopeState, SnapshotFile, SyncFile, SyncRecord,
    SyncScopeArgs, Transport, TransportError, compact, flush, parse_sync_file, pull, pull_settled,
    recover_removed_outgoing, restore_journal, sync_scope,
};

pub type Millis = i64;

pub fn now_ms() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| {
            Millis::try_from(d.as_millis()).unwrap_or(Millis::MAX)
        })
}
