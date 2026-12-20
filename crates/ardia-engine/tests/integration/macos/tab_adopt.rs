use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

fn manifest() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn adoptions() -> Value {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let scratch =
        std::env::temp_dir().join(format!("ardia-tab-adopt-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&scratch).expect("scratch directory");
    let executable = scratch.join("tab-adopt");
    let built = Command::new("c++")
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-I",
        ])
        .arg(manifest().join("src/macos"))
        .arg(manifest().join("tests/tab_adopt.mm"))
        .args(["-framework", "Foundation", "-o"])
        .arg(&executable)
        .output()
        .expect("c++ runs");
    let ran = built
        .status
        .success()
        .then(|| Command::new(&executable).output().expect("harness runs"));
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = ran.expect("harness built");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    serde_json::from_slice(&ran.stdout).expect("harness prints JSON")
}

#[test]
fn a_tab_adopted_mid_load_hears_the_load_it_missed() {
    let seen = adoptions();
    assert_eq!(
        seen["loading"],
        json!({
            "adopted": true,
            "attached": true,
            "heard": ["loading true attached", "progress 0.30"],
        }),
        "a tab that started loading before the bridge adopted it reports that load once adopted"
    );
    assert_eq!(
        seen["idle"],
        json!({ "adopted": true, "attached": true, "heard": [] }),
        "an idle tab reports nothing on adoption"
    );
    assert_eq!(
        seen["again"],
        json!({ "adopted": false, "attached": true, "heard": [] }),
        "a tab the bridge already adopted never hears the load twice"
    );
    assert_eq!(seen["none"], json!({ "adopted": false, "heard": [] }));
}

#[test]
fn the_bridge_adopts_tabs_only_through_the_replaying_helper() {
    let source = std::fs::read_to_string(manifest().join("src/macos/bridge.mm"))
        .expect("bridge.mm is readable");
    let assigned_directly = source.lines().filter(|line| {
        let line = line.trim();
        (line.contains(".delegate =") || line.contains("setDelegate:"))
            && line.contains("TabDelegate()")
    });
    assert_eq!(
        assigned_directly.collect::<Vec<_>>(),
        Vec::<&str>::new(),
        "a tab delegate set directly drops the load that started before it; use ardia_tab_adopt::Adopt"
    );
    assert!(source.contains("ardia_tab_adopt::Adopt(tab, TabDelegate())"));
}
