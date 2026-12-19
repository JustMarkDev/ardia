#[path = "content_rules/macos.rs"]
pub(crate) mod content_rules;
#[path = "downloads/macos.rs"]
pub(crate) mod downloads;
#[path = "host/macos.rs"]
pub(crate) mod host;
#[path = "macos/locale.rs"]
pub(crate) mod locale;
#[cfg(test)]
#[path = "native_audit.rs"]
pub(crate) mod native_audit;
#[path = "notification_workers/macos.rs"]
pub(crate) mod notification_workers;
#[path = "page_file/macos/mod.rs"]
pub(crate) mod page_file;
#[path = "macos/passkeys.rs"]
pub(crate) mod passkeys;
#[path = "services/macos.rs"]
pub(crate) mod services;
#[path = "site_sync/macos.rs"]
pub(crate) mod site_sync;

pub(crate) fn schedule_orphan_sweep(has_drained: bool) {
    if has_drained {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            std::time::Duration::ZERO,
            crate::retiring::release_orphans_here,
        );
    }
}
