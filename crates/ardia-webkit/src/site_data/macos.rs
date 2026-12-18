pub(super) use super::native::cancel_queued_writes;
pub use super::native::{
    execute_site_clear as execute_webkit_site_clear, read_with_cookie_completion,
    snapshot_site_clear as snapshot_webkit_site_clear, write_tracked,
};

pub type WebKitClearSnapshot = super::native::SiteClearSnapshot;
