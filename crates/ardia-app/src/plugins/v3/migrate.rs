use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::capabilities::{Capabilities, Capability};
use super::contributions::Contributions;
use super::grants::GrantBook;
use super::manifest::ManifestV3;
use crate::plugins::folders::{BUNDLED_FOLDER_ID, OFFICIAL_FOLDER, PinEntry};
use crate::plugins::official::{Store, folder_id, read_manifest_text};
use crate::plugins::records::{approval_hash, read_records};

pub const NOT_OFFICIAL: &str =
    "it isn't the copy Ardia's catalog pins, so it needs your review in Settings › Plugins";
pub const CHANGED_SINCE: &str =
    "it asks for access you haven't reviewed yet, so it needs your review in Settings › Plugins";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Migration {
    Migrated,
    Already,
    NotApproved,
    TurnedOff,
    NeedsReview(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyApproval {
    NotApproved,
    ScopeExpanded,
    Approved,
    ApprovedWithControl,
}

fn within_legacy(legacy: &Value, manifest: &ManifestV3) -> bool {
    let Capabilities {
        process: _,
        fs,
        net,
        webview,
        scripts,
        flags,
    } = &manifest.capabilities;
    if fs.is_some()
        || net.is_some()
        || !webview.is_empty()
        || scripts.is_some()
        || !flags.without(Capability::Programs).is_empty()
    {
        return false;
    }
    if !manifest.docks.is_empty()
        || !manifest.slots.is_empty()
        || !manifest.shortcuts.is_empty()
        || !manifest.commands.is_empty()
    {
        return false;
    }
    let Contributions {
        extensions: contrib_extensions,
        scripts: contrib_scripts,
        styles,
        themes,
        programs,
    } = &manifest.contributions;
    if !contrib_extensions.is_empty()
        || !contrib_scripts.is_empty()
        || !styles.is_empty()
        || !themes.is_empty()
    {
        return false;
    }
    let v2_programs: BTreeSet<&str> = legacy
        .get("contributes")
        .and_then(|contributes| contributes.get("programs"))
        .or_else(|| legacy.get("programs"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .collect();
    if flags.contains(Capability::Programs) && v2_programs.is_empty() {
        return false;
    }
    programs
        .iter()
        .all(|program| v2_programs.contains(program.name.as_str()))
}

pub fn legacy_approval(
    data_dir: &Path,
    catalog: &[PinEntry],
    name: &str,
    manifest: &ManifestV3,
) -> LegacyApproval {
    let Some(approved) = read_records(data_dir)
        .remove(name)
        .filter(|record| record.enabled)
        .and_then(|record| record.approved)
    else {
        return LegacyApproval::NotApproved;
    };
    let Some(entry) = catalog.iter().find(|entry| entry.name == name) else {
        return LegacyApproval::NotApproved;
    };
    let store = Store::new(data_dir.join(OFFICIAL_FOLDER));
    let Some(sha) = store.active_sha(name).filter(|sha| entry.trusts(sha)) else {
        return LegacyApproval::NotApproved;
    };
    let Ok(copy) = store.verified_copy(name, &sha, true) else {
        return LegacyApproval::NotApproved;
    };
    let Some(text) = read_manifest_text(&copy.path) else {
        return LegacyApproval::NotApproved;
    };
    let matches_record = approved == approval_hash(&text, &folder_id(&sha))
        || approved == approval_hash(&text, BUNDLED_FOLDER_ID);
    if !matches_record {
        return LegacyApproval::NotApproved;
    }
    let Ok(legacy) = serde_json::from_str::<Value>(&text) else {
        return LegacyApproval::NotApproved;
    };
    if !within_legacy(&legacy, manifest) {
        return LegacyApproval::ScopeExpanded;
    }
    if name == super::CONTROL_PLUGIN && legacy["permissions"]["control"] == true {
        LegacyApproval::ApprovedWithControl
    } else {
        LegacyApproval::Approved
    }
}

pub fn legacy_installed(data_dir: &Path, name: &str) -> bool {
    let store = Store::new(data_dir.join(OFFICIAL_FOLDER));
    store
        .active_sha(name)
        .is_some_and(|sha| store.verified_copy(name, &sha, true).is_ok())
}

pub fn legacy_enabled(data_dir: &Path, name: &str) -> bool {
    read_records(data_dir)
        .remove(name)
        .is_some_and(|record| record.enabled)
}

pub fn carry_over(
    book: &mut GrantBook,
    manifest: &ManifestV3,
    verified_official: bool,
    legacy: LegacyApproval,
) -> Result<Migration, String> {
    if !verified_official {
        return Ok(Migration::NeedsReview(NOT_OFFICIAL.to_owned()));
    }
    let hash = manifest.capability_hash();
    match book.get(&manifest.id) {
        Some(grants) if grants.approved == hash && grants.is_enabled() => {
            return Ok(Migration::Already);
        }
        Some(grants) if grants.approved == hash => return Ok(Migration::TurnedOff),
        Some(grants) if !grants.approved.is_empty() => {
            return Ok(Migration::NeedsReview(CHANGED_SINCE.to_owned()));
        }
        _ => {}
    }
    match legacy {
        LegacyApproval::NotApproved => return Ok(Migration::NotApproved),
        LegacyApproval::ScopeExpanded => {
            return Ok(Migration::NeedsReview(CHANGED_SINCE.to_owned()));
        }
        LegacyApproval::Approved | LegacyApproval::ApprovedWithControl => {}
    }
    book.migrate_official_grant(manifest, legacy == LegacyApproval::ApprovedWithControl)?;
    ardia_telemetry::counts::count("plugin_v3_migrated");
    Ok(Migration::Migrated)
}
