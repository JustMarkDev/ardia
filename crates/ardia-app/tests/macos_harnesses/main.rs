#[cfg(target_os = "macos")]
mod cases;
#[cfg(target_os = "macos")]
#[path = "../common/mod.rs"]
mod common;

fn main() {
    #[cfg(target_os = "macos")]
    {
        use cases::*;

        match std::env::args().nth(1).as_deref() {
            Some("applescript_main_thread") => applescript_main_thread::run(),
            Some("hosted_input") => hosted_input::run(),
            Some("native_popover_size") => native_popover_size::run(),
            Some("native_windows") => native_windows::run(),
            Some("password_popover") => password_popover::run(),
            Some("quit_question_attached") => quit_question_attached::run(),
            Some("webkit_exit_teardown") => webkit_exit_teardown::run(),
            Some("webkit_native") => webkit_native::run(),
            Some("webkit_tab_stores") => webkit_tab_stores::run(),
            Some("window_layers") => window_layers::run(),
            _ => {
                eprintln!("usage: macos_harnesses <harness_name>");
                std::process::exit(2);
            }
        }
    }
}
