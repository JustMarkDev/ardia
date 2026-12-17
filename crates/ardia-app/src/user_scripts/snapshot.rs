use std::io::{self, Read};
use std::path::Path;

use serde_json::Value;

use super::tree::{self, Dir};
use super::{
    EXTENSION_DIR, FolderState, GENERATION_FILE, GENERATION_LIMIT, MANIFEST_FILE, MANIFEST_LIMIT,
    SCRIPTS_DIR, UserScriptsFolder, chromium_version, extension_path_string, parse_generation,
    plain_name,
};

const TOP_KEYS: &[&str] = &[
    "manifest_version",
    "name",
    "version",
    "description",
    "content_scripts",
];
const ENTRY_KEYS: &[&str] = &[
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
    "run_at",
    "all_frames",
    "world",
    "match_about_blank",
    "match_origin_as_fallback",
];
const STRING_LIST_KEYS: &[&str] = &[
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
];
const FLAG_KEYS: &[&str] = &[
    "all_frames",
    "match_about_blank",
    "match_origin_as_fallback",
];
const RUN_ATS: &[&str] = &["document_start", "document_end", "document_idle"];
const WORLDS: &[&str] = &["ISOLATED", "MAIN"];

fn read_limited(file: std::fs::File, limit: u64) -> io::Result<String> {
    if file.metadata()?.len() > limit {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too large"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too large"));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf8"))
}

pub(super) fn read_text(dir: &Dir, name: &str, limit: u64) -> io::Result<Option<(String, String)>> {
    let Some(file) = dir.file(name)? else {
        return Ok(None);
    };
    let stamp = tree::stamp_of(&file.metadata()?);
    read_limited(file, limit).map(|text| Some((text, stamp)))
}

enum Generation {
    Missing,
    Bad(String),
    Value(i64),
}

fn read_generation(dir: &Dir, shown: &str, token: &mut String) -> Generation {
    match read_text(dir, GENERATION_FILE, GENERATION_LIMIT) {
        Ok(None) => {
            token.push_str("|-");
            Generation::Missing
        }
        Ok(Some((text, stamp))) => {
            token.push('|');
            token.push_str(text.trim());
            token.push('@');
            token.push_str(&stamp);
            if text.trim().is_empty() {
                return Generation::Missing;
            }
            match parse_generation(&text) {
                Some(value) => Generation::Value(value),
                None => Generation::Bad(format!("{shown} isn't a whole number")),
            }
        }
        Err(problem) => {
            token.push_str("|!");
            Generation::Bad(match problem.kind() {
                io::ErrorKind::FileTooLarge => format!("{shown} is too large"),
                io::ErrorKind::InvalidData => format!("{shown} isn't text"),
                _ => format!("{shown} isn't a plain file"),
            })
        }
    }
}

fn check_file(ext: &Dir, relative: &str, at: &str, token: &mut String) -> Result<(), String> {
    let quoted = format!("{at}: \"{relative}\"");
    let parts: Vec<&str> = relative.split('/').collect();
    let malformed = relative.is_empty() || parts.iter().any(|part| !plain_name(part));
    if malformed {
        return Err(format!(
            "{quoted} must be a plain relative path inside the extension"
        ));
    }
    let link = || format!("{quoted} must be a plain file, not a link");
    let missing = || format!("{quoted} is missing");
    let (last, folders) = parts.split_last().ok_or_else(missing)?;
    let mut owned: Option<Dir> = None;
    for part in folders {
        let current = owned.as_ref().unwrap_or(ext);
        owned = match current.sub(part) {
            Ok(Some(next)) => Some(next),
            Ok(None) => return Err(missing()),
            Err(_) => return Err(link()),
        };
    }
    let current = owned.as_ref().unwrap_or(ext);
    match current.file(last) {
        Ok(Some(file)) => {
            let stamp = file.metadata().map_err(|_| missing())?;
            token.push('|');
            token.push_str(relative);
            token.push('=');
            token.push_str(&tree::stamp_of(&stamp));
            Ok(())
        }
        Ok(None) => Err(missing()),
        Err(problem) if problem.kind() == io::ErrorKind::InvalidInput => Err(link()),
        Err(_) => Err(missing()),
    }
}

fn validate_in(ext: &Dir, token: &mut String) -> Result<(), String> {
    let text = match read_text(ext, MANIFEST_FILE, MANIFEST_LIMIT) {
        Ok(Some((text, stamp))) => {
            token.push_str("|manifest=");
            token.push_str(&stamp);
            text
        }
        Ok(None) => return Err("manifest.json is missing or isn't a plain file".into()),
        Err(problem) if problem.kind() == io::ErrorKind::FileTooLarge => {
            return Err("manifest.json is too large".into());
        }
        Err(_) => return Err("manifest.json is missing or isn't a plain file".into()),
    };
    let Value::Object(manifest) = serde_json::from_str::<Value>(&text)
        .map_err(|_| "manifest.json isn't a JSON object".to_owned())?
    else {
        return Err("manifest.json isn't a JSON object".into());
    };
    let mut extras: Vec<&str> = manifest
        .keys()
        .map(String::as_str)
        .filter(|key| !TOP_KEYS.contains(key))
        .collect();
    extras.sort_unstable();
    if let Some(extra) = extras.first() {
        return Err(format!("manifest.json may not contain \"{extra}\""));
    }
    let version_ok = manifest.get("manifest_version").and_then(Value::as_i64) == Some(3);
    if !version_ok {
        return Err("manifest_version must be 3".into());
    }
    if !manifest.get("name").is_some_and(Value::is_string) {
        return Err("name must be a string".into());
    }
    let Some(version) = manifest.get("version").and_then(Value::as_str) else {
        return Err("version must be a string".into());
    };
    if !chromium_version(version) {
        return Err(
            "version must be one to four dot-separated whole numbers, the first without leading zeros".into(),
        );
    }
    if let Some(description) = manifest.get("description")
        && !description.is_string()
    {
        return Err("description must be a string".into());
    }
    let Some(entries) = manifest.get("content_scripts").and_then(Value::as_array) else {
        return Err("content_scripts must be a list".into());
    };
    for (index, item) in entries.iter().enumerate() {
        let at = format!("content_scripts[{index}]");
        let Some(entry) = item.as_object() else {
            return Err(format!("{at} must be an object"));
        };
        let mut entry_extras: Vec<&str> = entry
            .keys()
            .map(String::as_str)
            .filter(|key| !ENTRY_KEYS.contains(key))
            .collect();
        entry_extras.sort_unstable();
        if let Some(extra) = entry_extras.first() {
            return Err(format!("{at} may not contain \"{extra}\""));
        }
        for key in STRING_LIST_KEYS {
            if let Some(value) = entry.get(*key) {
                let ok = value
                    .as_array()
                    .is_some_and(|list| list.iter().all(Value::is_string));
                if !ok {
                    return Err(format!("{at}.{key} must be a list of strings"));
                }
            }
        }
        for key in FLAG_KEYS {
            if let Some(value) = entry.get(*key)
                && !value.is_boolean()
            {
                return Err(format!("{at}.{key} must be true or false"));
            }
        }
        if let Some(run_at) = entry.get("run_at") {
            let ok = run_at
                .as_str()
                .is_some_and(|value| RUN_ATS.contains(&value));
            if !ok {
                return Err(format!(
                    "{at}.run_at must be document_start, document_end or document_idle"
                ));
            }
        }
        if let Some(world) = entry.get("world") {
            let ok = world.as_str().is_some_and(|value| WORLDS.contains(&value));
            if !ok {
                return Err(format!("{at}.world must be ISOLATED or MAIN"));
            }
        }
        for key in ["js", "css"] {
            if let Some(files) = entry.get(key).and_then(Value::as_array) {
                for file in files.iter().filter_map(Value::as_str) {
                    check_file(ext, file, &format!("{at}.{key}"), token)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn read_snapshot(scripts: &Dir, path: String) -> UserScriptsFolder {
    let mut token = String::new();
    let outer = read_generation(scripts, "Scripts/generation", &mut token);
    let ext = match scripts.sub(EXTENSION_DIR) {
        Ok(Some(ext)) => ext,
        Ok(None) => {
            token.push_str("|ext=-");
            let state = match outer {
                Generation::Value(generation) => FolderState::Absent { generation, path },
                Generation::Missing => FolderState::Empty,
                Generation::Bad(error) => FolderState::Invalid {
                    generation: 0,
                    path,
                    error,
                },
            };
            return UserScriptsFolder { state, token };
        }
        Err(_) => {
            token.push_str("|ext=!");
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: match outer {
                        Generation::Value(generation) => generation,
                        _ => 0,
                    },
                    path,
                    error: "Scripts/extension isn't a plain folder".into(),
                },
                token,
            };
        }
    };
    token.push_str("|ext=");
    token.push_str(&ext.stamp().unwrap_or_else(|_| "?".into()));
    let written = match outer {
        Generation::Value(generation) => Some(generation),
        Generation::Missing => None,
        Generation::Bad(error) => {
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: 0,
                    path,
                    error,
                },
                token,
            };
        }
    };
    let inner = match read_generation(&ext, "Scripts/extension/generation", &mut token) {
        Generation::Value(inner) => inner,
        Generation::Missing => {
            return UserScriptsFolder {
                state: FolderState::Pending {
                    generation: written,
                },
                token,
            };
        }
        Generation::Bad(error) => {
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: written.unwrap_or(0),
                    path,
                    error,
                },
                token,
            };
        }
    };
    if let Some(written) = written
        && inner < written
    {
        return UserScriptsFolder {
            state: FolderState::Pending {
                generation: Some(written),
            },
            token,
        };
    }
    let state = match validate_in(&ext, &mut token) {
        Ok(()) => FolderState::Ready {
            generation: inner,
            path,
        },
        Err(error) => FolderState::Invalid {
            generation: inner,
            path,
            error,
        },
    };
    UserScriptsFolder { state, token }
}

pub(super) enum Opened {
    Scripts(Dir),
    Refused(UserScriptsFolder),
    Trouble(String),
}

pub(super) fn open_scripts(data_dir: &Path) -> Opened {
    let root = match Dir::open(data_dir) {
        Ok(root) => root,
        Err(problem) => {
            return Opened::Trouble(format!("Couldn't open the data folder: {problem}"));
        }
    };
    match root.sub(SCRIPTS_DIR) {
        Ok(Some(dir)) => Opened::Scripts(dir),
        Ok(None) => match root
            .make_sub(SCRIPTS_DIR)
            .and_then(|()| root.sub(SCRIPTS_DIR))
        {
            Ok(Some(dir)) => Opened::Scripts(dir),
            Ok(None) => Opened::Trouble("Couldn't create Scripts".into()),
            Err(problem) => Opened::Trouble(format!("Couldn't create Scripts: {problem}")),
        },
        Err(_) => Opened::Refused(UserScriptsFolder {
            state: FolderState::Invalid {
                generation: 0,
                path: extension_path_string(data_dir),
                error: "Scripts isn't a plain folder".into(),
            },
            token: "|scripts=!".into(),
        }),
    }
}
