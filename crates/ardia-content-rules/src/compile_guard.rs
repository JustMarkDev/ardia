use std::path::Path;

use serde::{Deserialize, Serialize};

pub const MARKER_FILE: &str = "compiling.json";
pub const MOST_UNFINISHED_ATTEMPTS: u32 = 2;
pub const GAVE_UP: &str = "WebKit content rules stopped compiling after the last attempts quit Ardia. Turn off some filter lists to try again.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileMarker {
    pub key: String,
    pub attempts: u32,
}

pub fn next_attempt(earlier: Option<&CompileMarker>, key: &str) -> Option<CompileMarker> {
    let attempts = earlier
        .filter(|marker| marker.key == key)
        .map_or(0, |marker| marker.attempts);
    (attempts < MOST_UNFINISHED_ATTEMPTS).then(|| CompileMarker {
        key: key.to_owned(),
        attempts: attempts + 1,
    })
}

pub fn read(base: &Path) -> Option<CompileMarker> {
    std::fs::read(base.join(MARKER_FILE))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
}

pub fn write(base: &Path, marker: &CompileMarker) {
    let Ok(data) = serde_json::to_vec(marker) else {
        return;
    };
    let _ = std::fs::create_dir_all(base);
    let partial = base.join(".compiling.json.partial");
    if std::fs::write(&partial, data).is_ok()
        && std::fs::rename(&partial, base.join(MARKER_FILE)).is_err()
    {
        let _ = std::fs::remove_file(&partial);
    }
}

pub fn clear(base: &Path, key: &str) {
    if read(base).is_some_and(|marker| marker.key == key) {
        let _ = std::fs::remove_file(base.join(MARKER_FILE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_key_gets_its_first_attempt() {
        let first = next_attempt(None, "k").expect("first attempt");
        assert_eq!(first.attempts, 1);
        let other = CompileMarker {
            key: "old".into(),
            attempts: MOST_UNFINISHED_ATTEMPTS,
        };
        assert_eq!(next_attempt(Some(&other), "k"), Some(first));
    }

    #[test]
    fn a_key_that_kept_quitting_mid_compile_is_not_compiled_again() {
        let first = next_attempt(None, "k").expect("first attempt");
        let second = next_attempt(Some(&first), "k").expect("one retry");
        assert_eq!(second.attempts, 2);
        assert_eq!(next_attempt(Some(&second), "k"), None);
    }

    #[test]
    fn markers_survive_a_relaunch_and_clear_only_for_their_key() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(read(dir.path()), None);
        let marker = next_attempt(None, "k").expect("first attempt");
        write(dir.path(), &marker);
        assert_eq!(read(dir.path()), Some(marker.clone()));
        clear(dir.path(), "other");
        assert_eq!(read(dir.path()), Some(marker));
        clear(dir.path(), "k");
        assert_eq!(read(dir.path()), None);
    }
}
