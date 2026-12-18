use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_ui::plugins::disclosure::AccessToggle;
use serde_json::json;

use super::manager::{Manager, ManagerConfig};
use super::manifest::parse;
use super::official::receipts_path;
use super::programs::{LinkState, Linker, Request, SPOOFED_OFFICIAL, v3_places};
use super::test_support::{NoBrowser, Quiet};
use crate::plugins::folders::{PinEntry, folder_id};
use crate::plugins::official::tree_pinned;
use crate::plugins::programs;
use crate::plugins::programs::tests::{Scratch, program_file, programs_of, scratch, write_script};
use crate::plugins::records::approval_hash;

pub struct Bench {
    pub scratch: Scratch,
    pub data: PathBuf,
    pub config: PathBuf,
    pub manager: Arc<Manager>,
}

pub fn bench() -> Bench {
    let scratch = scratch();
    let data = scratch.root.join("data");
    let config = scratch.root.join("config");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    super::manager::upgrade::write_marker(
        &data,
        &super::manager::upgrade::UpgradeMarker {
            command_line_turned_on_once: true,
            ..Default::default()
        },
    )
    .unwrap();
    let manager = Manager::new(
        ManagerConfig::isolated(&data, &config, false),
        Arc::new(NoBrowser),
        Arc::new(Quiet),
    );
    manager.set_program_places(Ok(v3_places(scratch.places.clone())));
    Bench {
        scratch,
        data,
        config,
        manager,
    }
}

pub fn launcher(s: &Scratch, name: &str) -> PathBuf {
    s.places.bin_dir.join(program_file(name))
}

pub fn programs_manifest(id: &str, version: &str, programs: &str, extra: &str) -> String {
    format!(
        r#"{{"manifest":3,"id":"{id}","name":"{id}","version":"{version}"{extra},"capabilities":{{"programs":true}},"contributes":{{"programs":[{programs}]}}}}"#
    )
}

pub fn write_plugin(dir: &Path, text: &str, programs: &[&str]) {
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("plugin.json"), text).unwrap();
    for program in programs {
        write_script(&dir.join("bin").join(program_file(program)), program);
    }
}

pub fn trust(bench: &Bench, id: &str, dir: &Path) {
    let sha = "a".repeat(64);
    let digest = tree_pinned(dir).unwrap().payload().to_owned();
    let receipts = json!({ "version": 1, "plugins": { id: { "sha256": sha, "version": "", "digest": digest } } });
    let path = receipts_path(&bench.data);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, receipts.to_string()).unwrap();
    bench.manager.set_official_catalog(vec![PinEntry {
        name: id.into(),
        title: id.into(),
        icon: "terminal.fill".into(),
        version: String::new(),
        sha256: sha,
        trusted: Vec::new(),
        preselected: false,
        blurb: String::new(),
        file: None,
        url: None,
        reserved_programs: Vec::new(),
        example: None,
        legacy_install: None,
        v3: true,
    }]);
}

pub fn tool(name: &str) -> String {
    format!(r#"{{"name":"{name}","path":"bin/{}"}}"#, program_file(name))
}

pub fn enable(manager: &Arc<Manager>, id: &str) {
    manager.discover();
    manager.set_grant(id, AccessToggle::Enabled, true).unwrap();
    manager.enable(id).unwrap();
}

#[test]
fn programs_parse_strictly_and_need_the_programs_capability() {
    let ok = parse(&programs_manifest("kit", "1.0.0", &tool("kit"), "")).unwrap();
    assert_eq!(ok.contributions.programs[0].name, "kit");
    let bad = |programs: &str, caps: &str| {
        parse(&format!(
            r#"{{"manifest":3,"id":"kit","name":"Kit","capabilities":{caps},"contributes":{{"programs":[{programs}]}}}}"#
        ))
        .unwrap_err()
        .join("; ")
    };
    let caps = r#"{"programs":true}"#;
    assert!(bad(&tool("kit"), "{}").contains("needs capabilities.programs"));
    for traversal in [
        "../kit",
        "/bin/kit",
        "bin/../../kit",
        "~/kit",
        "bin\\\\kit",
        "c:kit",
    ] {
        let found = bad(&format!(r#"{{"name":"kit","path":"{traversal}"}}"#), caps);
        assert!(
            found.contains("must be a file in the plugin's folder"),
            "{traversal}: {found}"
        );
    }
    for name in ["Kit", "-kit", "k it", "kit.exe", "", "a/b"] {
        let found = bad(&format!(r#"{{"name":"{name}","path":"bin/kit"}}"#), caps);
        assert!(found.contains(".name must be"), "{name}: {found}");
    }
    let twice = format!("{},{}", tool("kit"), tool("kit"));
    assert!(bad(&twice, caps).contains("unique"));
    let five: Vec<String> = (0..5).map(|n| tool(&format!("k{n}"))).collect();
    assert!(bad(&five.join(","), caps).contains("at most 4"));
    let long = format!(
        r#"{{"name":"kit","path":"bin/kit","afterUpdate":[["{}"]]}}"#,
        "a".repeat(1025)
    );
    assert!(bad(&long, caps).contains("afterUpdate"));
    let many = r#"{"name":"kit","path":"bin/kit","afterUpdate":[["a"],["b"],["c"],["d"],["e"]]}"#;
    assert!(bad(many, caps).contains("afterUpdate"));
    let empty = r#"{"name":"kit","path":"bin/kit","afterUpdate":[[]]}"#;
    assert!(bad(empty, caps).contains("afterUpdate"));
    let unknown = r#"{"name":"kit","path":"bin/kit","run":"x"}"#;
    assert!(bad(unknown, caps).contains("run is not a program field"));
}

#[test]
fn reserved_names_official_and_claims_are_not_self_asserted() {
    let reserved = parse(&programs_manifest("tool", "1.0.0", &tool("ardia"), "")).unwrap_err();
    assert!(
        reserved
            .join(";")
            .contains("kept for Ardia's official cli plugin")
    );
    let spoof = parse(&programs_manifest(
        "tool",
        "1.0.0",
        &tool("tool"),
        r#","official":true"#,
    ))
    .unwrap_err();
    assert!(
        spoof
            .join(";")
            .contains("official is only for plugins Ardia's catalog lists")
    );
    let always = parse(&programs_manifest(
        "tool",
        "1.0.0",
        &tool("tool"),
        r#","alwaysOn":true"#,
    ))
    .unwrap_err();
    assert!(always.join(";").contains("alwaysOn is only for"));
    let claim = r#"{"name":"tool","path":"bin/tool","claim":true}"#;
    let claimed = parse(&programs_manifest("tool", "1.0.0", claim, "")).unwrap_err();
    assert!(claimed.join(";").contains("can only claim"));
    let unflagged = parse(&programs_manifest("cli", "1.0.0", &tool("ardia"), "")).unwrap_err();
    assert!(
        unflagged
            .join(";")
            .contains("kept for Ardia's official cli plugin")
    );
    let cli = parse(&programs_manifest(
        "cli",
        "1.0.0",
        r#"{"name":"ardia","path":"bin/ardia","claim":true,"example":"ardia tabs"}"#,
        r#","official":true,"alwaysOn":true,"telemetry":{"title":"The ardia command","items":["Command names"]}"#,
    ))
    .unwrap();
    assert!(cli.official && cli.always_on);
    assert_eq!(cli.telemetry.as_ref().unwrap().items, vec!["Command names"]);
    let bare = parse(&programs_manifest(
        "cli",
        "1.0.0",
        r#"{"name":"ardia","path":"bin/ardia"}"#,
        r#","official":true"#,
    ))
    .unwrap();
    assert_ne!(cli.capability_hash(), bare.capability_hash());
    let bench = bench();
    let dir = bench.config.join("plugins").join("cli");
    let text = programs_manifest("cli", "1.0.0", &tool("ardia"), r#","official":true"#);
    write_plugin(&dir, &text, &["ardia"]);
    let state = bench.manager.programs().link(Request {
        id: "cli".into(),
        dir,
        manifest: parse(&text).unwrap(),
        official: false,
        approved_hash: parse(&text).unwrap().capability_hash(),
    });
    assert_eq!(state, Some(LinkState::Failed(SPOOFED_OFFICIAL.into())));
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "ardia")).is_err());
}

#[test]
fn a_manifest_without_programs_keeps_its_capability_hash() {
    let plain = r#"{"manifest":3,"id":"p","name":"P","main":"m.ts","capabilities":{"tabs":true}}"#;
    let manifest = parse(plain).unwrap();
    let caps = serde_json::to_value(&manifest.capabilities).unwrap();
    assert!(caps.get("programs").is_none());
    let contributed = serde_json::to_value(&manifest.contributions).unwrap();
    assert!(contributed.get("programs").is_none());
}

#[test]
fn enabling_links_disabling_unlinks_and_uninstalling_removes_the_copy() {
    let bench = bench();
    let dir = bench.data.join("Plugins").join("tool");
    write_plugin(
        &dir,
        &programs_manifest("tool", "1.0.0", &tool("tool"), ""),
        &["tool"],
    );
    enable(&bench.manager, "tool");
    let entry = launcher(&bench.scratch, "tool");
    assert!(
        std::fs::symlink_metadata(&entry).is_ok(),
        "linked on enable"
    );
    let status = bench.manager.program_status("tool").unwrap();
    assert_eq!(status["state"], "linked");
    assert_eq!(status["linked"], json!(["tool"]));
    assert_eq!(status["failed"], json!([]));
    assert_eq!(
        status["binDir"],
        json!(bench.scratch.places.bin_dir.display().to_string())
    );
    let store = bench.scratch.root.join("ProgramsV3").join("tool");
    assert!(store.join("current").exists(), "copied into the v3 store");
    assert!(!bench.scratch.root.join("Programs").join("tool").exists());
    assert!(bench.manager.disable("tool"));
    assert!(
        std::fs::symlink_metadata(&entry).is_err(),
        "unlinked on disable"
    );
    enable(&bench.manager, "tool");
    assert!(std::fs::symlink_metadata(&entry).is_ok(), "linked again");
    bench.manager.uninstall("tool").unwrap();
    assert!(
        std::fs::symlink_metadata(&entry).is_err(),
        "unlinked on uninstall"
    );
    assert!(!store.exists(), "its copy is gone");
}

#[test]
fn the_programs_module_sees_and_relinks_only_its_own_programs() {
    let bench = bench();
    for id in ["alpha", "beta"] {
        let dir = bench.data.join("Plugins").join(id);
        write_plugin(&dir, &programs_manifest(id, "1.0.0", &tool(id), ""), &[id]);
        enable(&bench.manager, id);
    }
    let ctx = bench.manager.running("alpha").unwrap();
    assert!(super::host::programs::wanted(&ctx));
    let module = super::host::programs::module(&ctx, bench.manager.programs());
    let exports: Vec<&str> = module.exports.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(exports, vec!["status", "relink"]);
    for id in ["alpha", "beta"] {
        std::fs::remove_file(launcher(&bench.scratch, id)).unwrap();
    }
    let relinked = bench.manager.programs().relink("alpha").unwrap();
    assert!(
        matches!(relinked, LinkState::Linked { ref linked, .. } if linked == &vec!["alpha".to_owned()])
    );
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "alpha")).is_ok());
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "beta")).is_err());
    let status = bench.manager.programs().status("alpha", &ctx.manifest);
    assert_eq!(status["linked"], json!(["alpha"]));
    bench.manager.disable("alpha");
    assert!(bench.manager.programs().relink("alpha").is_err());
    let plain = r#"{"manifest":3,"id":"plain","name":"Plain","main":"m.js"}"#;
    let dir = bench.data.join("Plugins").join("plain");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.json"), plain).unwrap();
    std::fs::write(dir.join("m.js"), "").unwrap();
    enable(&bench.manager, "plain");
    assert!(!super::host::programs::wanted(
        &bench.manager.running("plain").unwrap()
    ));
    assert_eq!(
        bench.manager.program_status("plain").unwrap()["state"],
        "none"
    );
}

pub fn marking_plugin(dir: &Path, version: &str, marks: &Path) -> String {
    let step = format!(
        r#"{{"name":"kit","path":"bin/{}","afterUpdate":[["after",{}]]}}"#,
        program_file("kit"),
        serde_json::to_string(&marks.display().to_string()).unwrap()
    );
    let text = programs_manifest("kit", version, &step, "");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("plugin.json"), &text).unwrap();
    let script = dir.join("bin").join(program_file("kit"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&script, "#!/bin/sh\necho ran >> \"$2\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    std::fs::write(&script, "@echo ran>>\"%~2\"\r\n").unwrap();
    text
}

pub fn runs(marks: &Path) -> usize {
    std::fs::read_to_string(marks).map_or(0, |text| text.lines().count())
}

#[test]
fn after_update_runs_once_per_version_and_only_for_official_copies() {
    let bench = bench();
    let linker: &Arc<Linker> = bench.manager.programs();
    let dir = bench.config.join("plugins").join("kit");
    let marks = bench.scratch.root.join("marks.txt");
    let link = |text: &str, official: bool| {
        linker.link(Request {
            id: "kit".into(),
            dir: dir.clone(),
            manifest: parse(text).unwrap(),
            official,
            approved_hash: parse(text).unwrap().capability_hash(),
        })
    };
    let first = marking_plugin(&dir, "1.0.0", &marks);
    assert!(matches!(
        link(&first, false),
        Some(LinkState::Linked { .. })
    ));
    linker.join_after_updates();
    assert_eq!(runs(&marks), 0, "third-party plugins never run afterUpdate");
    assert!(matches!(link(&first, true), Some(LinkState::Linked { .. })));
    linker.join_after_updates();
    assert_eq!(runs(&marks), 0, "a copy without a receipt isn't official");
    trust(&bench, "kit", &dir);
    assert!(matches!(link(&first, true), Some(LinkState::Linked { .. })));
    linker.join_after_updates();
    assert_eq!(runs(&marks), 1, "runs for the first official copy");
    link(&first, true);
    linker.join_after_updates();
    assert_eq!(runs(&marks), 1, "not again for the same version");
    let bumped = marking_plugin(&dir, "1.1.0", &marks);
    link(&bumped, true);
    linker.join_after_updates();
    assert_eq!(
        runs(&marks),
        1,
        "a copy that no longer matches its receipt runs nothing"
    );
    trust(&bench, "kit", &dir);
    assert!(
        matches!(link(&bumped, true), Some(LinkState::Linked { ref version, .. }) if version.starts_with("1.1.0-"))
    );
    linker.join_after_updates();
    assert_eq!(runs(&marks), 2, "runs again on a version bump");
}

#[cfg(unix)]
#[test]
fn an_official_plugin_takes_over_its_v2_launcher_without_a_gap() {
    let bench = bench();
    let legacy = bench.scratch.places.clone();
    let old_target = legacy
        .store
        .join("cli")
        .join("current")
        .join("bin")
        .join(program_file("ardia"));
    std::fs::create_dir_all(old_target.parent().unwrap()).unwrap();
    write_script(&old_target, "old");
    std::fs::create_dir_all(&legacy.bin_dir).unwrap();
    let entry = launcher(&bench.scratch, "ardia");
    std::os::unix::fs::symlink(&old_target, &entry).unwrap();
    let dir = bench.config.join("plugins").join("cli");
    let text = programs_manifest("cli", "1.0.0", &tool("ardia"), r#","official":true"#);
    write_plugin(&dir, &text, &["ardia"]);
    let request = |official: bool| Request {
        id: "cli".into(),
        dir: dir.clone(),
        manifest: parse(&text).unwrap(),
        official,
        approved_hash: parse(&text).unwrap().capability_hash(),
    };
    let refused = bench.manager.programs().link(request(false));
    assert_eq!(refused, Some(LinkState::Failed(SPOOFED_OFFICIAL.into())));
    assert_eq!(std::fs::read_link(&entry).unwrap(), old_target, "untouched");
    let unproven = bench.manager.programs().link(request(true));
    assert_eq!(unproven, Some(LinkState::Failed(SPOOFED_OFFICIAL.into())));
    assert_eq!(
        std::fs::read_link(&entry).unwrap(),
        old_target,
        "still untouched"
    );
    trust(&bench, "cli", &dir);
    let linked = bench.manager.programs().link(request(true));
    let Some(LinkState::Linked { linked, failed, .. }) = linked else {
        panic!("{linked:?}");
    };
    assert_eq!(linked, vec!["ardia".to_owned()]);
    assert!(failed.is_empty(), "{failed:?}");
    let now = std::fs::read_link(&entry).unwrap();
    assert!(
        now.starts_with(bench.scratch.root.join("ProgramsV3").join("cli")),
        "{now:?}"
    );
}

#[test]
fn an_official_copy_that_changes_after_its_check_is_never_copied() {
    let bench = bench();
    let dir = bench.config.join("plugins").join("cli");
    let text = programs_manifest("cli", "1.0.0", &tool("ardia"), r#","official":true"#);
    write_plugin(&dir, &text, &["ardia"]);
    let pinned = Arc::new(tree_pinned(&dir).unwrap());
    write_script(&dir.join("bin").join(program_file("ardia")), "swapped");
    let id = folder_id(&dir).unwrap();
    let refused = programs::install_adopting(
        "cli",
        &dir,
        &id,
        &approval_hash(&text, &id),
        Some("1.0.0"),
        &programs_of(&["ardia"]),
        &v3_places(bench.scratch.places.clone()),
        None,
        Some(pinned),
    )
    .unwrap_err();
    assert!(refused.contains("doesn't match the download"), "{refused}");
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "ardia")).is_err());
}

#[test]
fn reloading_without_programs_withdraws_the_earlier_launcher() {
    let bench = bench();
    let dir = bench.data.join("Plugins").join("tool");
    write_plugin(
        &dir,
        &programs_manifest("tool", "1.0.0", &tool("tool"), ""),
        &["tool"],
    );
    enable(&bench.manager, "tool");
    let entry = launcher(&bench.scratch, "tool");
    assert!(std::fs::symlink_metadata(&entry).is_ok());

    std::fs::write(dir.join("main.js"), "export function activate() {}").unwrap();
    let plain = r#"{"manifest":3,"id":"tool","name":"tool","version":"2.0.0","main":"main.js","capabilities":{}}"#;
    std::fs::write(dir.join("plugin.json"), plain).unwrap();
    bench.manager.discover();
    bench
        .manager
        .set_grant("tool", AccessToggle::Enabled, true)
        .unwrap();
    bench.manager.reload("tool").unwrap();
    assert!(bench.manager.is_running("tool"));
    assert!(std::fs::symlink_metadata(&entry).is_err());
    assert!(bench.manager.programs().relink("tool").is_err());
}

#[test]
fn relink_rechecks_the_current_catalog_before_trusting_an_official_copy() {
    let bench = bench();
    let dir = bench.config.join("plugins").join("cli");
    let text = programs_manifest("cli", "1.0.0", &tool("ardia"), r#","official":true"#);
    write_plugin(&dir, &text, &["ardia"]);
    trust(&bench, "cli", &dir);
    let request = Request {
        id: "cli".into(),
        dir,
        manifest: parse(&text).unwrap(),
        official: true,
        approved_hash: parse(&text).unwrap().capability_hash(),
    };
    let linked = bench.manager.programs().link(request);
    assert!(matches!(linked, Some(LinkState::Linked { .. })));
    bench.manager.set_official_catalog(Vec::new());
    let relinked = bench.manager.programs().relink("cli").unwrap();
    assert_eq!(relinked, LinkState::Failed(SPOOFED_OFFICIAL.into()));
    assert!(std::fs::symlink_metadata(launcher(&bench.scratch, "ardia")).is_err());
}

#[test]
fn a_41_char_manifest_v3_id_links_its_programs() {
    let bench = bench();
    let id = "a".repeat(41);
    let dir = bench.data.join("Plugins").join(&id);
    write_plugin(
        &dir,
        &programs_manifest(&id, "1.0.0", &tool("long-tool"), ""),
        &["long-tool"],
    );
    enable(&bench.manager, &id);
    let entry = launcher(&bench.scratch, "long-tool");
    assert!(std::fs::symlink_metadata(&entry).is_ok());
    bench.manager.disable(&id);
    assert!(std::fs::symlink_metadata(&entry).is_err());
}
