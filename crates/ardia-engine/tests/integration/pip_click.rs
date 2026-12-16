#[cfg(target_os = "macos")]
#[test]
fn pip_double_click_in_the_centre_goes_back_to_the_tab_and_a_handle_click_untucks() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let scratch =
        std::env::temp_dir().join(format!("ardia-pip-click-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&scratch).expect("scratch directory");
    let executable = scratch.join("pip-click");
    let built = std::process::Command::new("c++")
        .args(["-std=c++20", "-Wall", "-Wextra", "-Werror", "-I"])
        .arg(manifest.join("src/macos/pip"))
        .arg(manifest.join("tests/pip_click.cc"))
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("c++ runs");
    let ran = built
        .status
        .success()
        .then(|| std::process::Command::new(executable).output());
    std::fs::remove_dir_all(scratch).expect("remove scratch directory");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = ran.expect("compiled test").expect("test runs");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
