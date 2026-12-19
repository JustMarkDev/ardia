#[path = "../support/macos_harness.rs"]
mod harness;

harness::macos_main! {
    #[path = "cases.rs"]
    mod cases;
    std::process::exit(cases::run());
}
