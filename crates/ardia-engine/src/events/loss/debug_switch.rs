use std::path::PathBuf;
use std::sync::OnceLock;

const SWITCH: &str = "ARDIA_DEBUG_LOSE_EVENTS_WHILE_FILE";

pub(super) fn losing_events() -> bool {
    static FILE: OnceLock<Option<PathBuf>> = OnceLock::new();
    FILE.get_or_init(|| std::env::var_os(SWITCH).map(PathBuf::from))
        .as_ref()
        .is_some_and(|file| file.exists())
}
