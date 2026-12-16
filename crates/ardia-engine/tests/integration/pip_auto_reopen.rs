#[test]
fn a_closed_auto_pip_stays_closed_until_its_tab_is_back_and_presses_never_close_it() {
    let ran = crate::pip_harness::build_and_run("pip-auto-reopen", "pip_auto_reopen.mm", &[]);
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(printed.contains("0 failed"), "{printed}");
}
