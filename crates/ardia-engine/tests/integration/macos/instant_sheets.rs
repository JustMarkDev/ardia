use std::process::Command;

#[test]
fn a_sheet_opens_and_closes_without_spinning_the_animation_loop() {
    let out = std::env::temp_dir().join(format!("ardia-instant-sheets-{}", std::process::id()));
    let built = Command::new("c++")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-Wall",
            "-Werror",
            "-Isrc/macos",
            "tests/instant_sheets.mm",
            "-framework",
            "AppKit",
            "-o",
        ])
        .arg(&out)
        .output()
        .expect("compile the sheet test");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(&out).output();
    std::fs::remove_file(out).expect("remove the sheet test");
    let ran = ran.expect("run the sheet test");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}
