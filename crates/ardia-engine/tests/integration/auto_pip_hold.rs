#[cfg(target_os = "macos")]
#[test]
fn a_picture_in_picture_closed_while_away_holds_chromes_sight_until_the_person_is_back() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = std::env::temp_dir().join(format!("ardia-auto-pip-hold-{}", std::process::id()));
    let built = std::process::Command::new("c++")
        .args(["-std=c++20", "-Wall", "-Werror", "-I"])
        .arg(manifest.join("src/macos/pip"))
        .arg(manifest.join("tests/auto_pip_hold.cc"))
        .arg("-o")
        .arg(&out)
        .output()
        .expect("c++ runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = std::process::Command::new(&out)
        .output()
        .expect("test runs");
    let _ = std::fs::remove_file(&out);
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "{printed}");
    assert!(printed.contains("auto-pip-hold: ok"), "{printed}");
}
