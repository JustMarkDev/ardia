use super::*;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

#[cfg(unix)]
pub use super::os::ardia_launcher::fixtures as launcher_fixtures;

pub struct Scratch {
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub places: Places,
}

pub fn scratch() -> Scratch {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let mut places = Places::new(root.join("Programs"), root.join("bin"));
    places.shadowable = vec![root.join("system")];
    places.confined = Some(root.clone());
    Scratch { dir, root, places }
}

pub fn plugin_folder(
    root: &Path,
    name: &str,
    version: &str,
    programs: &[&str],
) -> (PathBuf, String) {
    let folder = root.join("plugins").join(format!("{name}-{version}"));
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    let listed: Vec<String> = programs
        .iter()
        .map(|p| format!(r#"{{"name":"{p}","path":"bin/{}"}}"#, program_file(p)))
        .collect();
    let text = format!(
        r#"{{"manifest":2,"name":"{name}","title":"{name}","version":"{version}","contributes":{{"programs":[{}]}}}}"#,
        listed.join(",")
    );
    std::fs::write(folder.join(MANIFEST_FILE), &text).unwrap();
    for program in programs {
        let path = folder.join("bin").join(program_file(program));
        write_script(&path, &format!("{program} {version}"));
    }
    (folder, text)
}

pub fn program_file(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

#[cfg(unix)]
pub fn write_script(path: &Path, says: &str) {
    std::fs::write(path, format!("#!/bin/sh\necho {says}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(windows)]
pub fn write_script(path: &Path, says: &str) {
    std::fs::write(path, format!("@echo {says}\r\n")).unwrap();
}

pub fn programs_of(names: &[&str]) -> Vec<Program> {
    names
        .iter()
        .map(|n| Program {
            name: (*n).to_owned(),
            path: format!("bin/{}", program_file(n)),
        })
        .collect()
}

fn install_version(
    s: &Scratch,
    name: &str,
    version: &str,
    programs: &[&str],
) -> Result<Linked, String> {
    let (folder, text) = plugin_folder(&s.root, name, version, programs);
    let id = format!("id-{name}-{version}");
    install(
        name,
        &folder,
        &id,
        &approval_hash(&text, &id),
        Some(version),
        &programs_of(programs),
        &s.places,
    )
}

fn bin_target(s: &Scratch, program: &str) -> Option<String> {
    Bin::open(&s.places, false)
        .ok()?
        .target_bytes(program)
        .and_then(|target| String::from_utf8(target).ok())
}

fn bin_entry(s: &Scratch, program: &str) -> PathBuf {
    s.places.bin_dir.join(os::launcher_file(program))
}

#[cfg(unix)]
fn run_from_path(s: &Scratch, program: &str) -> String {
    std::fs::read_to_string(bin_entry(s, program)).unwrap()
}

#[cfg(windows)]
fn runnable_path(path: &Path) -> String {
    crate::plugins::os_fs::strip_verbatim_str(&path.to_string_lossy())
}

#[cfg(windows)]
fn run_from_path(s: &Scratch, program: &str) -> String {
    let ran = std::process::Command::new("cmd")
        .arg("/C")
        .arg(runnable_path(&bin_entry(s, program)))
        .output()
        .unwrap();
    eprintln!(
        "{} exited {:?}: {}",
        bin_entry(s, program).display(),
        ran.status,
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8_lossy(&ran.stdout).into_owned()
}

fn shadow_in(dir: &Path, name: &str) -> PathBuf {
    if cfg!(windows) {
        dir.join(format!("{name}.exe"))
    } else {
        dir.join(name)
    }
}

#[test]
fn installing_copies_seals_and_links_into_the_bin_folder() {
    let s = scratch();
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_eq!(linked.linked, vec!["kit".to_owned()]);
    assert!(linked.refused.is_empty());
    let current = s.places.plugin_store("kit").join(CURRENT);
    assert_eq!(link_target(&current), Some(linked.version.clone()));
    assert!(linked.version.starts_with("1.0.0-"));
    assert_eq!(
        bin_target(&s, "kit").map(String::into_bytes),
        Some(os::path_bytes(
            &s.places
                .plugin_store("kit")
                .join(CURRENT)
                .join("bin")
                .join(program_file("kit"))
        ))
    );
    assert!(run_from_path(&s, "kit").contains("kit 1.0.0"));
    let copied = s
        .places
        .plugin_store("kit")
        .join(&linked.version)
        .join("bin")
        .join(program_file("kit"));
    #[cfg(unix)]
    assert_eq!(std::fs::metadata(&copied).unwrap().mode() & 0o777, 0o555);
    #[cfg(windows)]
    assert!(std::fs::metadata(&copied).unwrap().permissions().readonly());
    assert!(
        s.places
            .plugin_store("kit")
            .join(&linked.version)
            .join(LEASES)
            .is_dir()
    );
    let again = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_eq!(again.version, linked.version);
    drop(s.dir);
}

#[test]
fn conflicts_are_refused_with_the_old_copy() {
    let s = scratch();
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    std::fs::write(bin_entry(&s, "taken"), b"mine").unwrap();
    std::fs::create_dir_all(s.root.join("system")).unwrap();
    let hidden = shadow_in(&s.root.join("system"), "ls");
    write_script(&hidden, "system ls");
    let linked = install_version(&s, "kit", "1.0.0", &["kit", "taken", "ls"]).unwrap();
    assert_eq!(linked.linked, vec!["kit".to_owned()]);
    assert_eq!(linked.refused["taken"].cause, Cause::Taken);
    assert_eq!(
        linked.refused["taken"].reason,
        format!(
            "{} is someone else's; remove it to use this one",
            s.places.bin_dir.join("taken").display()
        )
    );
    assert_eq!(linked.refused["ls"].cause, Cause::Shadowed);
    assert_eq!(
        linked.refused["ls"].reason,
        format!(
            "ls would hide {}, so it isn't put on PATH",
            hidden.display()
        )
    );
    assert_eq!(std::fs::read(bin_entry(&s, "taken")).unwrap(), b"mine");
    let other = install_version(&s, "other", "1.0.0", &["kit"]).unwrap();
    assert!(other.linked.is_empty());
    assert_eq!(other.refused["kit"].cause, Cause::OtherPlugin);
    assert_eq!(
        other.refused["kit"].reason,
        "kit comes from the kit plugin; turn that one off to use this one"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn both_path_orders_reach_ardias_own_launcher() {
    use launcher_fixtures::{executable, installed_stub, runtime};
    let _started = crate::telemetry::test_client::start_isolated(true);
    let counted = || {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get("plugin_programs_left_to_ardia_launcher")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    counted();
    let mut s = scratch();
    let in_bin = |s: &Scratch| std::fs::symlink_metadata(bin_entry(s, "ardia")).is_ok();
    let managed = |s: &Scratch| {
        std::fs::read_to_string(s.places.plugin_store("cli").join(CURRENT).join("bin/ardia"))
            .unwrap()
    };
    install_version(&s, "cli", "0.9.0", &["ardia"]).unwrap();
    assert!(run_from_path(&s, "ardia").contains("ardia 0.9.0"));
    assert_eq!(
        counted(),
        0,
        "with no launcher of its own the plugin's ardia is linked"
    );
    let system = s.root.join("system");
    let launch = runtime(&s.root.join("usr"));
    std::fs::create_dir_all(&system).unwrap();
    std::os::unix::fs::symlink(&launch, system.join("ardia")).unwrap();
    let isolated = install_version(&s, "cli", "0.9.1", &["ardia"]).unwrap();
    assert!(isolated.refused.is_empty());
    assert!(run_from_path(&s, "ardia").contains("ardia 0.9.1"));
    s.places.confined = None;
    let left = install_version(&s, "cli", "1.0.0", &["ardia"]).unwrap();
    assert_eq!(left.linked, vec!["ardia".to_owned()]);
    assert!(left.refused.is_empty(), "{:?}", left.refused);
    assert_eq!(
        std::fs::canonicalize(bin_entry(&s, "ardia")).unwrap(),
        launch
    );
    assert!(managed(&s).contains("ardia 1.0.0"));
    assert_eq!(counted(), 1);
    std::fs::remove_file(system.join("ardia")).unwrap();
    std::fs::remove_file(&launch).unwrap();
    let launch = runtime(&s.root.join("new-prefix"));
    executable(
        &system.join("ardia"),
        &installed_stub(&s.root.join("new-prefix")),
    );
    let stub = install_version(&s, "cli", "1.1.0", &["ardia"]).unwrap();
    assert_eq!(stub.linked, vec!["ardia".to_owned()]);
    assert_eq!(
        std::fs::canonicalize(bin_entry(&s, "ardia")).unwrap(),
        launch
    );
    assert!(managed(&s).contains("ardia 1.1.0"));
    withdraw_all_but(
        &BTreeSet::new(),
        &s.places,
        &BTreeSet::from(["cli".to_owned()]),
    );
    assert!(!in_bin(&s));
    assert!(link_target(&s.places.plugin_store("cli").join(CURRENT)).is_none());
    assert!(
        std::fs::symlink_metadata(s.places.plugin_store("cli").join(launcher::BROWSER)).is_err()
    );
    assert!(s.places.plugin_store("cli").join(&stub.version).is_dir());
    withdraw("cli", &s.places, false);
    assert!(!in_bin(&s));
    write_script(
        &bin_entry(&s, "ardia"),
        "someone else's ardia in the bin folder",
    );
    let taken = install_version(&s, "cli", "1.1.0", &["ardia"]).unwrap();
    assert_eq!(taken.refused["ardia"].cause, Cause::Taken);
    assert!(run_from_path(&s, "ardia").contains("someone else's ardia in the bin folder"));
    std::fs::remove_file(bin_entry(&s, "ardia")).unwrap();
    let other_system = s.root.join("other-system");
    std::fs::create_dir_all(&other_system).unwrap();
    let hidden = other_system.join("ardia");
    write_script(&hidden, "someone else's ardia");
    let mut places = s.places.clone();
    places.shadowable = vec![system, other_system];
    let s = Scratch { places, ..s };
    counted();
    let refused = install_version(&s, "cli", "1.2.0", &["ardia"]).unwrap();
    assert_eq!(refused.refused["ardia"].cause, Cause::Shadowed);
    assert_eq!(
        refused.refused["ardia"].reason,
        format!(
            "ardia would hide {}, so it isn't put on PATH",
            hidden.display()
        )
    );
    assert!(!in_bin(&s));
    assert_eq!(counted(), 0);
}

#[test]
fn updates_keep_the_previous_version_and_a_refused_update_keeps_the_old_one() {
    let s = scratch();
    let first = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let second = install_version(&s, "kit", "1.1.0", &["kit"]).unwrap();
    let store = s.places.plugin_store("kit");
    assert_eq!(
        link_target(&store.join(CURRENT)),
        Some(second.version.clone())
    );
    assert_eq!(
        link_target(&store.join(PREVIOUS)),
        Some(first.version.clone())
    );
    assert!(run_from_path(&s, "kit").contains("1.1.0"));
    let third = install_version(&s, "kit", "1.2.0", &["kit"]).unwrap();
    assert!(!store.join(&first.version).exists());
    assert_eq!(link_target(&store.join(PREVIOUS)), Some(second.version));

    std::fs::write(bin_entry(&s, "extra"), b"mine").unwrap();
    let held = install_version(&s, "kit", "2.0.0", &["kit", "extra"]).unwrap();
    assert!(held.linked.is_empty());
    assert_eq!(held.kept, Some(third.version.clone()));
    assert_eq!(held.refused["extra"].cause, Cause::Taken);
    assert_eq!(link_target(&store.join(CURRENT)), Some(third.version));
    assert!(run_from_path(&s, "kit").contains("1.2.0"));
}

#[test]
fn programs_that_go_away_are_unlinked_and_withdraw_and_remove_clean_up() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit", "kit-helper"]).unwrap();
    assert!(bin_target(&s, "kit-helper").is_some());
    install_version(&s, "kit", "1.1.0", &["kit"]).unwrap();
    assert!(bin_target(&s, "kit-helper").is_none());
    let tool = install_version(&s, "tool", "1.0.0", &["tool"]).unwrap();
    withdraw("kit", &s.places, false);
    assert!(bin_target(&s, "kit").is_none());
    assert!(link_target(&s.places.plugin_store("kit").join(CURRENT)).is_none());
    assert!(bin_target(&s, "tool").is_some());
    assert!(remove("kit", &s.places));
    assert!(!s.places.plugin_store("kit").exists());
    withdraw_all_but(
        &BTreeSet::new(),
        &s.places,
        &BTreeSet::from(["tool".to_owned()]),
    );
    assert!(bin_target(&s, "tool").is_none());
    assert!(link_target(&s.places.plugin_store("tool").join(CURRENT)).is_none());
    assert!(s.places.plugin_store("tool").join(&tool.version).is_dir());
    let reenabled = install_version(&s, "tool", "1.0.0", &["tool"]).unwrap();
    assert_eq!(reenabled.version, tool.version);
    assert_eq!(
        link_target(&s.places.plugin_store("tool").join(CURRENT)),
        Some(tool.version)
    );
}

#[cfg(unix)]
#[test]
fn links_in_a_plugin_are_refused() {
    let s = scratch();
    let (folder, text) = plugin_folder(&s.root, "kit", "1.0.0", &["kit"]);
    std::os::unix::fs::symlink("/etc/hosts", folder.join("hosts")).unwrap();
    let error = install(
        "kit",
        &folder,
        "id",
        &approval_hash(&text, "id"),
        Some("1.0.0"),
        &programs_of(&["kit"]),
        &s.places,
    )
    .err()
    .unwrap();
    assert_eq!(
        error,
        "hosts is a link; a plugin's programs may not contain links"
    );
}

#[test]
fn reserved_names_and_changed_manifests_in_a_plugin_are_refused() {
    let s = scratch();
    let (folder, text) = plugin_folder(&s.root, "kit", "1.0.0", &["kit"]);
    std::fs::create_dir(folder.join(LEASES)).unwrap();
    let error = install(
        "kit",
        &folder,
        "id",
        &approval_hash(&text, "id"),
        Some("1.0.0"),
        &programs_of(&["kit"]),
        &s.places,
    )
    .err()
    .unwrap();
    assert_eq!(error, ".leases is reserved for Ardia");
    std::fs::remove_dir(folder.join(LEASES)).unwrap();
    let error = install(
        "kit",
        &folder,
        "id",
        "not-the-approval",
        Some("1.0.0"),
        &programs_of(&["kit"]),
        &s.places,
    )
    .err()
    .unwrap();
    assert_eq!(error, "its plugin.json changed since you approved it");
    let error = install(
        "kit",
        &folder,
        "id",
        &approval_hash(&text, "id"),
        Some("1.0.0"),
        &programs_of(&["missing"]),
        &s.places,
    )
    .err()
    .unwrap();
    assert_eq!(
        error,
        format!(
            "its program bin/{} isn't an executable file in its folder",
            program_file("missing")
        )
    );
}

#[cfg(unix)]
#[test]
fn scratch_instances_only_link_inside_their_data_folder() {
    let s = scratch();
    let data = s.root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    assert_eq!(
        places_for(&data, true, None, None).err().unwrap(),
        SCRATCH_NEEDS_BIN
    );
    assert_eq!(
        places_for(&data, true, None, Some("cliHome=/x"))
            .err()
            .unwrap(),
        SCRATCH_NEEDS_BIN
    );
    let outside = format!("cliBinDir={}", s.root.join("elsewhere").display());
    assert_eq!(
        places_for(&data, true, None, Some(&outside)).err().unwrap(),
        SCRATCH_OUTSIDE
    );
    let climbing = format!("cliBinDir={}/bin/../../escape", data.display());
    assert_eq!(
        places_for(&data, true, None, Some(&climbing))
            .err()
            .unwrap(),
        SCRATCH_OUTSIDE
    );
    std::fs::create_dir_all(s.root.join("real-bin")).unwrap();
    std::os::unix::fs::symlink(s.root.join("real-bin"), data.join("sneaky")).unwrap();
    let sneaky = format!("cliBinDir={}/sneaky/bin", data.display());
    assert_eq!(
        places_for(&data, true, None, Some(&sneaky)).err().unwrap(),
        SCRATCH_OUTSIDE
    );
    let inside = format!("cliBinDir={}/bin", data.display());
    let places = places_for(&data, true, None, Some(&inside)).unwrap();
    assert_eq!(places.bin_dir, data.join("bin"));
    assert_eq!(places.store, data.join("Programs"));
    assert_eq!(places.confined, Some(data.clone()));
    std::fs::create_dir_all(data.join("bin")).unwrap();
    std::fs::remove_dir(data.join("bin")).unwrap();
    std::os::unix::fs::symlink(s.root.join("real-bin"), data.join("bin")).unwrap();
    let refused = Bin::open(&places, true).err().unwrap();
    assert_eq!(refused.reason, SCRATCH_OUTSIDE);
    let home = Path::new("/Users/nobody");
    let real = places_for(&data, false, Some(home), None).unwrap();
    assert_eq!(real.bin_dir, home.join(".local/bin"));
    let expected_store = if ardia_platform::OsKind::current().is_mac() {
        home.join("Library/Application Support/Ardia/Programs")
    } else {
        data.join("Programs")
    };
    assert_eq!(real.store, expected_store);
    assert_eq!(real.confined, None);
}

#[cfg(unix)]
#[test]
fn a_shared_bin_folder_is_refused() {
    let s = scratch();
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    std::fs::set_permissions(&s.places.bin_dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert!(linked.linked.is_empty());
    assert_eq!(linked.refused["kit"].cause, Cause::BinShared);
}

#[test]
fn registry_claims_and_names() {
    let claims = BTreeMap::from([("ardia".to_owned(), "cli".to_owned())]);
    assert_eq!(registry_refusal(&claims, "ardia", "cli", true), None);
    assert_eq!(
        registry_refusal(&claims, "ardia", "cli", false).as_deref(),
        Some("ardia belongs to Ardia's official cli plugin")
    );
    assert_eq!(
        registry_refusal(&claims, "ardia", "other", true).as_deref(),
        Some("ardia belongs to Ardia's official cli plugin")
    );
    assert_eq!(registry_refusal(&claims, "kit", "other", false), None);
    assert_eq!(
        version_folder_name(Some("1.2.3"), "abcdef0123456789"),
        "1.2.3-abcdef012345"
    );
    assert_eq!(version_folder_name(Some("../x y"), "ab"), "xy-ab");
    assert_eq!(version_folder_name(None, "ab"), "0.0.0-ab");
    let store = Path::new("/s/Programs");
    assert_eq!(
        launcher_owner(b"/s/Programs/kit/current/bin/kit", store).as_deref(),
        Some("kit")
    );
    assert_eq!(launcher_owner(b"/s/Programs/kit/1.0/bin/kit", store), None);
    assert_eq!(launcher_owner(b"/s/Programs/kit/current/../x", store), None);
    assert_eq!(
        launcher_owner(b"/elsewhere/kit/current/bin/kit", store),
        None
    );
}

#[cfg(unix)]
fn official_tool(s: &Scratch) -> (PathBuf, String, String, Vec<Program>) {
    use crate::plugins::official::tests::{fetch_from, good_archive, manifest, pin_entry};
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    let fetched = fetch_from(&s.root.join("data"), &entry, &archive).unwrap();
    let id = crate::plugins::official::folder_id(&entry.sha256);
    let approved = approval_hash(&manifest("kit", "1.0.0", ""), &id);
    let programs = vec![Program {
        name: "kit".into(),
        path: "bin/tool".into(),
    }];
    (fetched.copy, id, approved, programs)
}

#[cfg(unix)]
#[test]
fn an_official_copy_whose_program_was_rewritten_after_its_check_is_never_copied_to_path() {
    let s = scratch();
    let (copy, id, approved, programs) = official_tool(&s);
    let linked = install(
        "kit",
        &copy,
        &id,
        &approved,
        Some("1.0.0"),
        &programs,
        &s.places,
    )
    .unwrap();
    assert_eq!(linked.linked, vec!["kit".to_owned()]);
    let tampered = scratch();
    let (copy, id, approved, programs) = official_tool(&tampered);
    let tool = copy.join("bin/tool");
    std::fs::set_permissions(copy.join("bin"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&tool, b"#!/bin/sh\necho no\n").unwrap();
    assert!(crate::plugins::official::seal(&copy));
    let Err(error) = install(
        "kit",
        &copy,
        &id,
        &approved,
        Some("1.0.0"),
        &programs,
        &tampered.places,
    ) else {
        panic!("a rewritten official program is refused");
    };
    assert!(
        error.contains("doesn't match the download this Ardia trusts"),
        "{error}"
    );
    assert!(!tampered.places.bin_dir.join("kit").exists());
}

#[cfg(unix)]
#[test]
fn an_installed_official_program_whose_bytes_changed_is_staged_again_not_reused() {
    let s = scratch();
    let (copy, id, approved, programs) = official_tool(&s);
    let original = std::fs::read(copy.join("bin/tool")).unwrap();
    let first = install(
        "kit",
        &copy,
        &id,
        &approved,
        Some("1.0.0"),
        &programs,
        &s.places,
    )
    .unwrap();
    let installed = s.places.plugin_store("kit").join(&first.version);
    let tool = installed.join("bin/tool");
    std::fs::set_permissions(
        installed.join("bin"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&tool, b"#!/bin/sh\necho tampered\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::set_permissions(
        installed.join("bin"),
        std::fs::Permissions::from_mode(0o555),
    )
    .unwrap();
    let again = install(
        "kit",
        &copy,
        &id,
        &approved,
        Some("1.0.0"),
        &programs,
        &s.places,
    )
    .unwrap();
    assert_ne!(
        again.version, first.version,
        "the changed copy isn't reused"
    );
    let current = s.places.plugin_store("kit").join(&again.version);
    assert_eq!(std::fs::read(current.join("bin/tool")).unwrap(), original);
    assert_eq!(
        std::fs::read(std::fs::canonicalize(s.places.bin_dir.join("kit")).unwrap()).unwrap(),
        original,
        "PATH runs the archive's bytes"
    );
}

#[test]
fn a_launcher_keeps_running_whatever_version_is_current() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let before = bin_target(&s, "kit").expect("a launcher of ours");
    assert!(run_from_path(&s, "kit").contains("kit 1.0.0"));
    install_version(&s, "kit", "1.1.0", &["kit"]).unwrap();
    assert_eq!(
        bin_target(&s, "kit"),
        Some(before),
        "the launcher itself never changes; only the current pointer moves"
    );
    assert!(run_from_path(&s, "kit").contains("kit 1.1.0"));
    withdraw("kit", &s.places, false);
    assert!(!bin_entry(&s, "kit").exists());
}

#[cfg(windows)]
#[test]
fn a_windows_launcher_someone_else_wrote_is_never_taken_as_ours() {
    let s = scratch();
    let target = os::path_bytes(
        &s.places
            .plugin_store("kit")
            .join(CURRENT)
            .join("bin")
            .join("kit.cmd"),
    );
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    std::fs::create_dir_all(&s.places.store).unwrap();
    let ours = os::launcher_text(&target, &s.places.store, &s.places.bin_dir).unwrap();
    std::fs::write(
        bin_entry(&s, "kit"),
        format!("{ours}@echo and something else\r\n"),
    )
    .unwrap();
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_eq!(linked.refused["kit"].cause, Cause::Taken);
    let mut sneaky = target;
    sneaky.extend_from_slice(b"\" & del C:\\x");
    assert!(os::launcher_text(&sneaky, &s.places.store, &s.places.bin_dir).is_none());
    let elsewhere = os::path_bytes(Path::new(r"C:\elsewhere\kit\current\kit.cmd"));
    assert!(os::launcher_text(&elsewhere, &s.places.store, &s.places.bin_dir).is_none());
}

#[cfg(windows)]
#[test]
fn a_windows_update_refused_before_it_switches_keeps_the_old_pointer() {
    let s = scratch();
    let first = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    std::fs::write(bin_entry(&s, "extra"), b"mine").unwrap();
    let held = install_version(&s, "kit", "2.0.0", &["kit", "extra"]).unwrap();
    assert_eq!(held.kept, Some(first.version.clone()));
    assert_eq!(
        link_target(&s.places.plugin_store("kit").join(CURRENT)),
        Some(first.version)
    );
    assert!(run_from_path(&s, "kit").contains("kit 1.0.0"));
}

#[test]
fn a_launcher_reaches_the_store_by_an_ascii_path_from_its_own_folder() {
    assert_eq!(
        os::cmd::climb(
            "C:/Users/José/AppData/Local/Ardia/bin",
            "C:/Users/José/AppData/Local/Ardia/Programs"
        )
        .as_deref(),
        Some("..\\Programs\\")
    );
    assert_eq!(
        os::cmd::climb("C:/Data/bin/deeper", "c:/data/Programs").as_deref(),
        Some("..\\..\\Programs\\")
    );
    assert_eq!(os::cmd::climb("C:/a/bin", "D:/a/Programs"), None);
    assert_eq!(os::cmd::climb("C:/a/bin", "C:/Josée/Programs"), None);
    assert_eq!(os::cmd::climb("C:/a/bin", "C:/a/100%/Programs"), None);
}

#[test]
fn a_launcher_clears_and_checks_the_version_before_it_runs_anything() {
    let text = os::cmd::text("kit", CURRENT, "bin/kit.cmd", "..\\Programs\\").unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let at = |wanted: &dyn Fn(&str) -> bool| lines.iter().position(|line| wanted(line)).unwrap();
    let cleared = at(&|line| line == "@set \"ARDIA_VERSION=\"");
    let read = at(&|line| line.starts_with("@set /p ARDIA_VERSION="));
    let checked = at(&|line| line.starts_with("@for %%c in (0 1 2"));
    let refused = at(&|line| line == "@if not \"!ARDIA_REST!\"==\"#\" exit /b 1");
    let closed = at(&|line| line == "@endlocal");
    let ran = at(&|line| line.contains("%ARDIA_VERSION%\\bin\\kit.cmd"));
    assert!(
        cleared < read && read < checked && checked < refused && refused < closed && closed < ran
    );
    assert_eq!(
        text.matches("%~dp0..\\Programs\\kit\\current").count(),
        1,
        "current is read once, and the value read is the value checked and run"
    );
    assert!(!text.contains("findstr"));
    assert!(
        !lines[ran].contains('!'),
        "the run line has no delayed expansion to trip on"
    );
    assert!(text.starts_with("@setlocal DisableDelayedExpansion\r\n"));
    assert_eq!(os::cmd::marker_of(&text), Some("kit/current/bin/kit.cmd"));
    assert!(text.is_ascii());
    for hostile in [
        "bin/a&b.cmd",
        "bin/%x%.cmd",
        "bin/../x.cmd",
        "bin/a\"b.cmd",
        "bin/é.cmd",
    ] {
        assert_eq!(
            os::cmd::text("kit", CURRENT, hostile, ""),
            None,
            "{hostile}"
        );
    }
}

#[test]
fn only_a_plain_version_folder_name_counts_as_a_version() {
    for good in [
        "1.0.0-abcdef012345",
        "0.0.0-ab",
        "2.1.0-abc-r1234567",
        "1.0+build",
    ] {
        assert!(os::cmd::is_version(good), "{good}");
    }
    for bad in [
        "",
        ".",
        "..",
        "-1",
        ".hidden",
        "1.0 & calc",
        "1.0\\..",
        "a/b",
        "C:x",
        "1%x%",
        "é",
    ] {
        assert!(!os::cmd::is_version(bad), "{bad}");
    }
}

#[test]
fn a_launcher_that_cant_be_created_never_removes_what_was_there() {
    let s = scratch();
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    std::fs::create_dir_all(s.places.plugin_store("kit")).unwrap();
    let entry = bin_entry(&s, "kit");
    std::fs::write(&entry, b"someone else's").unwrap();
    let target = os::path_bytes(
        &s.places
            .plugin_store("kit")
            .join(CURRENT)
            .join("bin")
            .join(program_file("kit")),
    );
    let bin = Bin::open(&s.places, false).unwrap();
    assert!(!os::write_launcher(
        &bin.entry("kit"),
        &target,
        &s.places.store
    ));
    assert_eq!(std::fs::read(&entry).unwrap(), b"someone else's");
}

#[cfg(windows)]
#[test]
fn a_windows_launcher_refuses_a_current_pointer_that_isnt_a_plain_version() {
    let s = scratch();
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let pointer = s.places.plugin_store("kit").join(CURRENT);
    let run = |preset: Option<&str>| {
        let mut command = std::process::Command::new("cmd");
        command.arg("/C").arg(runnable_path(&bin_entry(&s, "kit")));
        if let Some(preset) = preset {
            command.env("ARDIA_VERSION", preset);
        }
        command.output().unwrap()
    };
    for hostile in [
        "..\\..\\evil\r\n",
        "1.0.0 & echo pwned\r\n",
        "%COMSPEC%\r\n",
        "\r\n",
        "",
    ] {
        std::fs::write(&pointer, hostile).unwrap();
        let ran = run(Some(&linked.version));
        assert!(!ran.status.success(), "{hostile:?}");
        assert!(
            !String::from_utf8_lossy(&ran.stdout).contains("kit 1.0.0"),
            "{hostile:?}"
        );
        assert!(
            !String::from_utf8_lossy(&ran.stdout).contains("pwned"),
            "{hostile:?}"
        );
    }
    std::fs::write(&pointer, format!("{}\r\n", linked.version)).unwrap();
    assert!(String::from_utf8_lossy(&run(Some("..\\..")).stdout).contains("kit 1.0.0"));
}

#[cfg(windows)]
#[test]
fn a_windows_bin_folder_others_may_write_is_refused() {
    let s = scratch();
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    let granted = std::process::Command::new("icacls")
        .arg(&s.places.bin_dir)
        .args(["/grant", "*S-1-1-0:(M)"])
        .output()
        .unwrap();
    assert!(granted.status.success());
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert!(linked.linked.is_empty());
    assert_eq!(linked.refused["kit"].cause, Cause::BinShared);
}

#[test]
fn a_windows_launcher_is_never_shadowed_by_a_runnable_file_beside_it() {
    assert_eq!(
        os::cmd::shadowing_extensions(".COM;.EXE;.BAT;.CMD;.PS1"),
        vec![".com", ".exe", ".bat", ".ps1"]
    );
    assert!(os::cmd::shadowing_extensions("").contains(&".exe".to_owned()));
    assert!(os::cmd::shadowing_extensions("").contains(&".ps1".to_owned()));
    assert_eq!(
        os::cmd::shadowing_extensions(".EXE;;bad;.%X%;.cmd"),
        vec![".exe", ".ps1"]
    );
}

#[cfg(windows)]
#[test]
fn a_windows_program_with_an_exe_beside_its_launcher_is_refused() {
    let s = scratch();
    std::fs::create_dir_all(&s.places.bin_dir).unwrap();
    let beside = s.places.bin_dir.join("kit.exe");
    std::fs::write(&beside, b"someone else's").unwrap();
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert!(linked.linked.is_empty());
    assert_eq!(linked.refused["kit"].cause, Cause::Taken);
    assert!(
        linked.refused["kit"].reason.contains("kit.exe"),
        "{}",
        linked.refused["kit"].reason
    );
    assert!(!bin_entry(&s, "kit").exists());
}

#[test]
fn a_launcher_that_appears_after_the_check_is_never_overwritten() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let bin = Bin::open(&s.places, false).unwrap();
    let target = os::path_bytes(
        &s.places
            .plugin_store("kit")
            .join(CURRENT)
            .join("bin")
            .join(program_file("other")),
    );
    let appeared = bin_entry(&s, "other");
    std::fs::write(&appeared, b"someone else's").unwrap();
    let refused =
        commit_link(&bin, "other", &s.places.bin_dir, &target, &Seen::Absent).unwrap_err();
    assert_eq!(refused.cause, Cause::Taken);
    assert_eq!(std::fs::read(&appeared).unwrap(), b"someone else's");
    let checked = bin.target_bytes("kit").unwrap();
    let ours = bin_entry(&s, "kit");
    std::fs::remove_file(&ours).unwrap();
    std::fs::write(&ours, b"swapped in").unwrap();
    let refused = commit_link(
        &bin,
        "kit",
        &s.places.bin_dir,
        &target,
        &Seen::Present(checked),
    )
    .unwrap_err();
    assert_eq!(refused.cause, Cause::Taken);
    assert_eq!(std::fs::read(&ours).unwrap(), b"swapped in");
}

#[test]
fn a_rollback_leaves_a_launcher_another_installer_replaced_alone() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let bin = Bin::open(&s.places, false).unwrap();
    let before = bin.target_bytes("kit").unwrap();
    let store = s.places.plugin_store("kit").join(CURRENT).join("bin");
    let ours = os::path_bytes(&store.join(program_file("other")));
    let written = commit_link(
        &bin,
        "kit",
        &s.places.bin_dir,
        &ours,
        &Seen::Present(before.clone()),
    )
    .unwrap();
    assert_eq!(written, LinkedOne::Written(ours.clone()));
    let theirs = os::path_bytes(&store.join(program_file("theirs")));
    assert_eq!(bin.swap("kit", &ours, &theirs), Swapped::Done);
    assert!(!put_back_launcher(
        &bin,
        "kit",
        &written,
        Some((&before, &bin.store))
    ));
    assert_eq!(bin.target_bytes("kit"), Some(theirs.clone()));
    let fresh = commit_link(&bin, "fresh", &s.places.bin_dir, &ours, &Seen::Absent).unwrap();
    assert_eq!(bin.swap("fresh", &ours, &theirs), Swapped::Done);
    assert!(!put_back_launcher(&bin, "fresh", &fresh, None));
    assert_eq!(bin.target_bytes("fresh"), Some(theirs.clone()));
    assert!(put_back_launcher(
        &bin,
        "kit",
        &LinkedOne::Kept,
        Some((&before, &bin.store))
    ));
    assert_eq!(bin.target_bytes("kit"), Some(theirs));
    let undone = commit_link(&bin, "undone", &s.places.bin_dir, &ours, &Seen::Absent).unwrap();
    assert!(put_back_launcher(&bin, "undone", &undone, None));
    assert_eq!(bin.exists("undone"), Some(false));
    assert!(!put_back_launcher(&bin, "undone", &undone, None));
    assert!(
        hidden_leftovers(&s).is_empty(),
        "{:?}",
        hidden_leftovers(&s)
    );
}

fn hidden_leftovers(s: &Scratch) -> Vec<String> {
    std::fs::read_dir(&s.places.bin_dir)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with('.') && !name.ends_with(".lock"))
        .collect()
}

#[test]
fn a_launcher_replaced_between_the_check_and_the_swap_is_never_overwritten() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let bin = Bin::open(&s.places, false).unwrap();
    let checked = bin.target_bytes("kit").unwrap();
    let target = os::path_bytes(
        &s.places
            .plugin_store("kit")
            .join(CURRENT)
            .join("bin")
            .join(program_file("other")),
    );
    let ours = bin_entry(&s, "kit");
    let swapped = bin.swap_after("kit", &checked, &target, || {
        std::fs::remove_file(&ours).unwrap();
        std::fs::write(&ours, b"swapped in").unwrap();
    });
    assert_eq!(swapped, Swapped::Changed);
    assert_eq!(std::fs::read(&ours).unwrap(), b"swapped in");
    assert!(
        hidden_leftovers(&s).is_empty(),
        "{:?}",
        hidden_leftovers(&s)
    );
    std::fs::remove_file(&ours).unwrap();
    let swapped = bin.swap_after("kit", &checked, &target, || {});
    assert_eq!(swapped, Swapped::Changed);
    assert!(!ours.exists());
    assert!(
        hidden_leftovers(&s).is_empty(),
        "{:?}",
        hidden_leftovers(&s)
    );
}

#[cfg(unix)]
#[test]
fn a_failed_pointer_swap_preserves_the_live_link_and_leaves_no_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    assert!(pointer::swap(folder, CURRENT, "original"));
    assert!(!pointer::swap(folder, CURRENT, "invalid\0target"));
    assert_eq!(pointer::read(folder, CURRENT).as_deref(), Some("original"));
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
}

#[test]
fn concurrent_readers_always_find_the_launcher_and_both_version_pointers() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{TrySendError, sync_channel};

    let s = scratch();
    let store = s.places.plugin_store("kit");
    let programs = ["kit", "other"];
    let versions = ["1.0.0", "2.0.0"].map(|version| {
        install_version(&s, "kit", version, &programs)
            .unwrap()
            .version
    });
    let bin = Bin::open(&s.places, false).unwrap();
    let targets = programs.map(|name| bin.target_bytes(name).unwrap());
    let entry = bin.entry("kit");
    let check = || {
        #[cfg(unix)]
        let target = os::path_bytes(&std::fs::read_link(&entry).expect("PATH link vanished"));
        #[cfg(windows)]
        let target = os::read_launcher(&entry, &bin.store).expect("missing or partial PATH shim");
        assert!(targets.contains(&target));
        for name in [CURRENT, PREVIOUS] {
            let version = pointer::read(&store, name).expect("version pointer vanished");
            assert!(versions.contains(&version));
        }
        #[cfg(unix)]
        std::fs::metadata(&entry).expect("PATH link stopped resolving");
    };
    struct StopOnDrop<'a>(&'a AtomicBool);
    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    let swapping = AtomicBool::new(true);
    std::thread::scope(|scope| {
        let stop_crowd = StopOnDrop(&swapping);
        let (ready, reads) = sync_channel(1);
        let reader = scope.spawn(move || {
            loop {
                check();
                if let Err(TrySendError::Disconnected(())) = ready.try_send(()) {
                    break;
                }
            }
        });
        let crowd: Vec<_> = (0..3)
            .map(|_| {
                scope.spawn(|| {
                    while swapping.load(Ordering::Acquire) {
                        check();
                    }
                })
            })
            .collect();
        for i in 0..1024 {
            let old = i % 2;
            let new = 1 - old;
            reads.recv().unwrap();
            assert!(pointer::swap(&store, PREVIOUS, &versions[new]));
            assert!(pointer::swap(&store, CURRENT, &versions[old]));
            assert_eq!(bin.swap("kit", &targets[old], &targets[new]), Swapped::Done);
        }
        drop(stop_crowd);
        drop(reads);
        reader.join().unwrap();
        for reader in crowd {
            reader.join().unwrap();
        }
    });
    assert!(hidden_leftovers(&s).is_empty());
}

#[test]
fn a_checked_launcher_is_swapped_in_place_with_nothing_left_behind() {
    let s = scratch();
    install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let bin = Bin::open(&s.places, false).unwrap();
    let checked = bin.target_bytes("kit").unwrap();
    let target = os::path_bytes(
        &s.places
            .plugin_store("kit")
            .join(CURRENT)
            .join("bin")
            .join(program_file("other")),
    );
    assert_eq!(bin.swap("kit", &checked, &target), Swapped::Done);
    assert_eq!(bin.target_bytes("kit"), Some(target.clone()));
    assert!(
        hidden_leftovers(&s).is_empty(),
        "{:?}",
        hidden_leftovers(&s)
    );
    assert_eq!(bin.swap("kit", &checked, &target), Swapped::Changed);
    assert_eq!(bin.target_bytes("kit"), Some(target));
    assert!(
        hidden_leftovers(&s).is_empty(),
        "{:?}",
        hidden_leftovers(&s)
    );
}

#[cfg(unix)]
#[test]
fn an_update_whose_launcher_fails_after_the_switch_rolls_current_back() {
    let s = scratch();
    let first = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    std::fs::set_permissions(&s.places.bin_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let held = install_version(&s, "kit", "2.0.0", &["kit", "extra"]);
    std::fs::set_permissions(&s.places.bin_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let held = held.unwrap();
    assert_eq!(held.refused["extra"].cause, Cause::Io);
    assert!(held.linked.is_empty());
    assert_eq!(held.kept, Some(first.version.clone()));
    assert_eq!(
        link_target(&s.places.plugin_store("kit").join(CURRENT)),
        Some(first.version)
    );
    assert!(run_from_path(&s, "kit").contains("kit 1.0.0"));
    assert!(!bin_entry(&s, "extra").exists());
}

#[cfg(windows)]
#[test]
fn a_windows_launcher_runs_from_a_profile_folder_with_accents() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap();
    let root = real.join("José");
    std::fs::create_dir_all(&root).unwrap();
    let mut places = Places::new(root.join("Programs"), root.join("bin"));
    places.shadowable = vec![root.join("system")];
    places.confined = Some(real);
    let s = Scratch { dir, root, places };
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_eq!(linked.linked, vec!["kit".to_owned()]);
    let launcher = std::fs::read(bin_entry(&s, "kit")).unwrap();
    assert!(
        launcher.is_ascii(),
        "the launcher never spells out the accented folder"
    );
    let ran = std::process::Command::new("cmd")
        .arg("/C")
        .arg(runnable_path(&bin_entry(&s, "kit")))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    assert!(
        String::from_utf8_lossy(&ran.stdout).contains("kit 1.0.0"),
        "{ran:?}"
    );
}

#[cfg(windows)]
#[test]
fn a_windows_program_never_hides_a_system_tool_of_any_pathext_kind() {
    let s = scratch();
    let system = s.root.join("system");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("certmgr.msc"), b"console").unwrap();
    std::fs::write(system.join("helper.vbs"), b"script").unwrap();
    let linked = install_version(&s, "kit", "1.0.0", &["kit", "certmgr", "helper"]).unwrap();
    assert_eq!(linked.linked, vec!["kit".to_owned()]);
    assert_eq!(linked.refused["certmgr"].cause, Cause::Shadowed);
    assert!(linked.refused["certmgr"].reason.contains("certmgr.msc"));
    assert_eq!(linked.refused["helper"].cause, Cause::Shadowed);
}

#[cfg(windows)]
#[test]
fn a_windows_bin_folder_reached_through_a_junction_is_refused() {
    let s = scratch();
    let real = s.root.join("real-bin");
    std::fs::create_dir_all(&real).unwrap();
    let junction = s.root.join("bin");
    let made = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(runnable_path(&junction))
        .arg(runnable_path(&real))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let linked = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert!(linked.linked.is_empty());
    assert_eq!(linked.refused["kit"].cause, Cause::BinFolder);
    assert!(std::fs::read_dir(&real).unwrap().next().is_none());
}

#[test]
fn a_reused_copy_always_has_a_private_lease_folder() {
    let s = scratch();
    let first = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    let copy = s.places.plugin_store("kit").join(&first.version);
    std::fs::remove_dir(copy.join(LEASES)).unwrap();
    let again = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_eq!(again.version, first.version);
    assert!(is_real_folder(&copy.join(LEASES)));
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(copy.join(LEASES)).unwrap().mode() & 0o777,
        0o700
    );
    std::fs::remove_dir(copy.join(LEASES)).unwrap();
    std::fs::write(copy.join(LEASES), b"not a folder").unwrap();
    let restaged = install_version(&s, "kit", "1.0.0", &["kit"]).unwrap();
    assert_ne!(restaged.version, first.version);
    assert!(is_real_folder(
        &s.places
            .plugin_store("kit")
            .join(&restaged.version)
            .join(LEASES)
    ));
}

#[test]
fn a_program_path_a_cmd_launcher_cant_spell_is_refused_up_front() {
    assert!(os::cmd::launchable("bin/kit.cmd"));
    assert!(os::cmd::launchable("tools/v1.2/kit-cli.exe"));
    for hostile in [
        "bin/a&b.cmd",
        "bin/100%.exe",
        "bin/é.cmd",
        "bin/a!b.exe",
        "bin/../kit.cmd",
        "bin//kit.cmd",
        "c:/kit.cmd",
    ] {
        assert!(!os::cmd::launchable(hostile), "{hostile}");
    }
}

#[cfg(windows)]
#[test]
fn a_windows_install_refuses_an_unlaunchable_program_before_switching() {
    let s = scratch();
    let (folder, text) = plugin_folder(&s.root, "kit", "1.0.0", &["kit"]);
    let id = "id-kit";
    let error = install(
        "kit",
        &folder,
        id,
        &approval_hash(&text, id),
        Some("1.0.0"),
        &[Program {
            name: "kit".into(),
            path: "bin/a&b.cmd".into(),
        }],
        &s.places,
    )
    .err()
    .unwrap();
    assert!(error.contains("bin/a&b.cmd"), "{error}");
    assert_eq!(
        link_target(&s.places.plugin_store("kit").join(CURRENT)),
        None
    );
}
