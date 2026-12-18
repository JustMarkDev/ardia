pub(super) use super::native::cancel_queued_writes;
pub use super::native::{
    execute_site_clear as execute_webkit_site_clear,
    snapshot_site_clear as snapshot_webkit_site_clear,
};

pub type WebKitClearSnapshot = super::native::SiteClearSnapshot;
