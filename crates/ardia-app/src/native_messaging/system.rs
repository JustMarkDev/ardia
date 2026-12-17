use super::stamp::{
    FileStamp, HelperStamp, SourceFingerprint, capture_source_fingerprint, clear_sync_stamp,
    file_stamp, helper_stamp, save_sync_stamp_if_consistent, watched_host_names,
};
#[cfg(test)]
use super::{AFTER_DISCOVERY_HOOK, BEFORE_STAMP_SAVE_HOOK, FAILING_SYSTEM_READS, run_sync_hook};
use super::{Probe, is_usable_with, manifest_path, open_capped, read_capped_file, sync_manifests};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const CHROME_SYSTEM_DIR: &str = "/Library/Google/Chrome/NativeMessagingHosts";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownHost {
    pub name: String,
    pub description: String,
    pub path: String,
    pub origins: Vec<String>,
}

pub(super) fn known(name: &str, description: &str, path: &str, ids: &[&str]) -> KnownHost {
    KnownHost {
        name: name.into(),
        description: description.into(),
        path: path.into(),
        origins: ids
            .iter()
            .map(|id| format!("chrome-extension://{id}/"))
            .collect(),
    }
}

pub fn known_hosts() -> Vec<KnownHost> {
    vec![
        known(
            "com.1password.1password",
            "1Password BrowserSupport",
            "/Applications/1Password.app/Contents/Library/LoginItems/1Password Browser Helper.app/Contents/MacOS/1Password-BrowserSupport",
            &[
                "hjlinigoblmkhjejkmbegnoaljkphmgo",
                "gejiddohjgogedgjnonbofjigllpkmbf",
                "khgocmkkpikpnmmkgmdnfckapcdkgfaf",
                "aeblfdkhhhdcdjpifhhbdiojplfjncoa",
                "dppgmdbiimibapkepcbdbmkaabgiofem",
            ],
        ),
        known(
            "com.8bit.bitwarden",
            "Bitwarden desktop <-> browser bridge",
            "/Applications/Bitwarden.app/Contents/MacOS/desktop_proxy",
            &[
                "nngceckbapebfimnlniiiahkandclblb",
                "hccnnhgbibccigepcmlgppchkpfdophk",
                "jbkfoedolllekgbhcbcoahefnbanhhlh",
                "ccnckbpmaceehanjmeomladnmlffdjgn",
            ],
        ),
        known(
            "org.keepassxc.keepassxc_browser",
            "KeePassXC integration with native messaging support",
            "/Applications/KeePassXC.app/Contents/MacOS/keepassxc-proxy",
            &[
                "pdffhmdngciaglkoonimfcmckehcpafo",
                "oboonakemofpalcgghocfoadofidjkkk",
            ],
        ),
        known(
            "me.proton.pass.nm",
            "Proton Pass host for native messaging with the desktop app",
            "/Applications/Proton Pass.app/Contents/Resources/assets/proton_pass_nm_host",
            &[
                "ghmbeldphafepmbegfdlkpapadhbakde",
                "hlaiofkbmjenhgeinjlmkafaipackfjh",
                "gcllgfdnfnllodcaambdaknbipemelie",
            ],
        ),
        known(
            "com.adguard.browser_extension_host.nm",
            "AdGuard Native message connector",
            "/Applications/Adguard.app/Contents/MacOS/adguard-nm",
            &[
                "fbohpolgemkbfphodcfgnpjcmedcjhpn",
                "hhaeiccdiaojoofohjiennalnphobkaf",
                "mkphddcgnalfkgjbklbepofehokofiek",
                "lcelghcpbepaoamjahfegdgocagfgpdi",
                "calilkfbhgibagenlbchfbiafnacldki",
            ],
        ),
    ]
}

pub const SYSTEM_REGISTERED: &[&str] = &["com.apple.passwordmanager"];

#[derive(Clone, Debug)]
pub struct Places {
    pub system_dir: PathBuf,
    pub known: Vec<KnownHost>,
    pub system_registered: Vec<String>,
}

impl Default for Places {
    fn default() -> Self {
        Places {
            system_dir: PathBuf::from(CHROME_SYSTEM_DIR),
            known: known_hosts(),
            system_registered: SYSTEM_REGISTERED.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

enum SystemManifestRead {
    Missing,
    NonRegularOrOversized,
    ReadError,
    Loaded { bytes: Vec<u8>, stamp: FileStamp },
}

struct SystemManifestInspection {
    usable: Option<Vec<u8>>,
    referenced_helper: Option<HelperStamp>,
    read_error: bool,
    drifted: bool,
}

fn read_system_manifest(path: &Path) -> SystemManifestRead {
    #[cfg(test)]
    if FAILING_SYSTEM_READS.with(|names| {
        path.file_name()
            .and_then(|file| file.to_str())
            .and_then(|file| file.strip_suffix(".json"))
            .is_some_and(|name| names.borrow().contains(name))
    }) {
        return SystemManifestRead::ReadError;
    }
    let (file, stamp) = match open_capped(path, true) {
        Ok(Some((file, meta))) => (file, file_stamp(&meta)),
        Ok(None) => return SystemManifestRead::NonRegularOrOversized,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(path).is_err_and(|metadata_error| {
                    metadata_error.kind() == std::io::ErrorKind::NotFound
                }) =>
        {
            return SystemManifestRead::Missing;
        }
        Err(_) => return SystemManifestRead::ReadError,
    };
    match read_capped_file(file) {
        Ok(Some(bytes)) => SystemManifestRead::Loaded { bytes, stamp },
        Ok(None) => SystemManifestRead::NonRegularOrOversized,
        Err(_) => SystemManifestRead::ReadError,
    }
}

fn inspect_system_manifest(
    system_dir: &Path,
    name: &str,
    expected_stamp: Option<&FileStamp>,
    known_helpers: &[HelperStamp],
) -> SystemManifestInspection {
    let (bytes, stamp) = match read_system_manifest(&manifest_path(system_dir, name)) {
        SystemManifestRead::Missing => {
            return SystemManifestInspection {
                usable: None,
                referenced_helper: None,
                read_error: false,
                drifted: expected_stamp.is_some(),
            };
        }
        SystemManifestRead::NonRegularOrOversized => {
            return SystemManifestInspection {
                usable: None,
                referenced_helper: None,
                read_error: false,
                drifted: expected_stamp.is_none(),
            };
        }
        SystemManifestRead::ReadError => {
            return SystemManifestInspection {
                usable: None,
                referenced_helper: None,
                read_error: true,
                drifted: false,
            };
        }
        SystemManifestRead::Loaded { bytes, stamp } => (bytes, stamp),
    };
    let drifted = expected_stamp != Some(&stamp);
    let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) else {
        return SystemManifestInspection {
            usable: None,
            referenced_helper: None,
            read_error: false,
            drifted,
        };
    };
    let referenced_path = manifest
        .as_object()
        .and_then(|fields| fields.get("path"))
        .and_then(Value::as_str)
        .filter(|path| Path::new(path).is_absolute());
    let (helper_executable, referenced_helper) = match referenced_path {
        Some(path) => {
            if let Some(known) = known_helpers.iter().find(|entry| entry.path == path) {
                (known.executable, None)
            } else {
                let observed = helper_stamp(path);
                let executable = observed.executable;
                (executable, Some(observed))
            }
        }
        None => (false, None),
    };
    let usable = is_usable_with(&manifest, name, |_| helper_executable).then_some(bytes);
    SystemManifestInspection {
        usable,
        referenced_helper,
        read_error: false,
        drifted,
    }
}

pub(super) fn app_bundle_of(path: &str) -> Option<&str> {
    path.find(".app/").map(|at| &path[..at + 4])
}

pub fn built_in_manifest(host: &KnownHost) -> Value {
    json!({
        "name": host.name,
        "description": host.description,
        "path": host.path,
        "type": "stdio",
        "allowed_origins": host.origins,
    })
}

struct DiscoveredHosts {
    hosts: BTreeMap<String, Vec<u8>>,
    unusable: usize,
    unreadable: BTreeSet<String>,
    pre_source: SourceFingerprint,
    source_drifted: bool,
}

fn discover_hosts(places: &Places, watched: &BTreeSet<String>) -> DiscoveredHosts {
    let mut pre_source = capture_source_fingerprint(places, watched, &[]);
    let mut hosts = BTreeMap::new();
    let mut unusable = 0;
    let mut unreadable = BTreeSet::new();
    let mut source_drifted = false;
    let mut referenced_helpers: BTreeMap<String, HelperStamp> = BTreeMap::new();
    for (index, host) in places.known.iter().enumerate() {
        let built_in = built_in_manifest(host);
        let expected_stamp = pre_source
            .system_manifests
            .get(&host.name)
            .and_then(Option::as_ref);
        let inspection = inspect_system_manifest(
            &places.system_dir,
            &host.name,
            expected_stamp,
            &pre_source.known_helpers,
        );
        if inspection.read_error {
            unreadable.insert(host.name.clone());
        }
        if inspection.drifted {
            source_drifted = true;
        }
        if let Some(helper) = inspection.referenced_helper
            && let Some(existing) = referenced_helpers.insert(helper.path.clone(), helper.clone())
            && existing != helper
        {
            source_drifted = true;
        }
        if let Some(system) = inspection.usable {
            hosts.insert(host.name.clone(), system);
        } else if is_usable_with(&built_in, &host.name, |_| {
            pre_source.known_helpers[index].executable
        }) {
            if let Ok(bytes) = serde_json::to_vec_pretty(&built_in) {
                hosts.insert(host.name.clone(), bytes);
            }
        } else if pre_source.known_bundles[index].is_some() {
            unusable += 1;
        }
    }
    for name in &places.system_registered {
        let expected_stamp = pre_source
            .system_manifests
            .get(name)
            .and_then(Option::as_ref);
        let inspection = inspect_system_manifest(
            &places.system_dir,
            name,
            expected_stamp,
            &pre_source.known_helpers,
        );
        if inspection.read_error {
            unreadable.insert(name.clone());
        }
        if inspection.drifted {
            source_drifted = true;
        }
        if let Some(helper) = inspection.referenced_helper
            && let Some(existing) = referenced_helpers.insert(helper.path.clone(), helper.clone())
            && existing != helper
        {
            source_drifted = true;
        }
        if let Some(system) = inspection.usable {
            hosts.insert(name.clone(), system);
        }
    }
    pre_source.referenced_helpers = referenced_helpers.into_values().collect();
    DiscoveredHosts {
        hosts,
        unusable,
        unreadable,
        pre_source,
        source_drifted,
    }
}

pub fn sync_hosts(user_data_dir: &Path, places: &Places) -> Probe {
    let watched = watched_host_names(places);
    let discovered = discover_hosts(places, &watched);
    #[cfg(test)]
    run_sync_hook(&AFTER_DISCOVERY_HOOK);
    let (probe, complete, observed_target) = sync_manifests(
        user_data_dir,
        discovered.hosts,
        discovered.unusable,
        &discovered.unreadable,
        Some(&watched),
    );
    #[cfg(test)]
    run_sync_hook(&BEFORE_STAMP_SAVE_HOOK);
    let can_stamp = complete
        && probe.missing == 0
        && discovered.unreadable.is_empty()
        && !discovered.source_drifted;
    if can_stamp && let Some(observed_target) = observed_target {
        save_sync_stamp_if_consistent(
            user_data_dir,
            places,
            &watched,
            &discovered.pre_source,
            &observed_target,
            probe,
        );
    } else {
        clear_sync_stamp(user_data_dir);
    }
    probe
}
