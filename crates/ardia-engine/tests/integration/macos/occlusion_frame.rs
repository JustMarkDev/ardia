use std::process::Command;

#[test]
fn an_occluded_page_keeps_pixels_behind_the_replacement_compositor() {
    let out = std::env::temp_dir().join(format!("ardia-occlusion-{}", std::process::id()));
    let built = Command::new("c++")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-Wall",
            "-Werror",
            "-Wno-incomplete-implementation",
            "-Isrc/macos",
            "-isystem",
            "../../engine/ardiacore/src/ardia/core/public",
            "tests/occlusion_frame.mm",
            "-framework",
            "AppKit",
            "-framework",
            "QuartzCore",
            "-o",
        ])
        .arg(&out)
        .output()
        .expect("compile the AppKit test");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(&out).output();
    std::fs::remove_file(out).expect("remove the AppKit test");
    let ran = ran.expect("run the AppKit test");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[path = "../../../proofs/occlusion.rs"]
mod lifecycle;
