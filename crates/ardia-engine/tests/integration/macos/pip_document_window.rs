#[test]
fn a_document_pip_window_never_activates_ardia_on_a_press_and_back_to_tab_activates_it() {
    super::pip_harness::build_and_run(
        "pip-document-window",
        "pip_document_window.mm",
        &[("ARDIA_BACKGROUND", "1")],
    );
}
