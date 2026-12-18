use std::path::{Path, PathBuf};

use serde_json::json;

use super::{CANCEL, Warning, WarningAnswer};

pub fn read_pick(pick: &str) -> WarningAnswer {
    let words: Vec<&str> = pick
        .split([',', '\n'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect();
    WarningAnswer {
        confirmed: words.contains(&"confirm"),
        suppressed: words.contains(&"suppress"),
        dismissed: false,
    }
}

pub fn test_answer(warning: &Warning, file: &Path) -> Option<WarningAnswer> {
    let dump = json!({
        "kind": "confirm",
        "warning": warning.kind.setting(),
        "title": warning.title,
        "message": warning.message,
        "confirmTitle": warning.confirm,
        "cancelTitle": CANCEL,
        "suppression": warning.suppression,
        "windowId": warning.window.as_ref().map(|w| w.as_str()),
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&dump) {
        let staged = file.with_extension("json.tmp");
        if std::fs::write(&staged, bytes).is_ok() {
            let _ = std::fs::rename(&staged, file);
        }
    }
    let mut pick_name = file.as_os_str().to_owned();
    pick_name.push(".pick");
    let pick_file = PathBuf::from(pick_name);
    let pick = std::fs::read_to_string(&pick_file).ok();
    let _ = std::fs::remove_file(&pick_file);
    pick.map(|pick| read_pick(&pick))
}
