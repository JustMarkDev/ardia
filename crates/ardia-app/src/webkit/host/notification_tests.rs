use crate::webkit::notifications::tests::notes_coordinator;

#[test]
fn a_hosted_background_launch_uses_silent_notifiers() {
    let crate::cli::CliOutcome::Run(cfg) =
        crate::cli::parse(["ardia".into(), "--background".into()], &|_| None)
    else {
        panic!("the hosted launch arguments must parse");
    };
    let active = |l, bg| notes_coordinator(l, bg).web_notifier().app_active();
    assert!(cfg.background && !active("fg-notes", false) && active("bg-notes", cfg.background));
    assert!(crate::notifications::system(cfg.background, None).app_active());
}
