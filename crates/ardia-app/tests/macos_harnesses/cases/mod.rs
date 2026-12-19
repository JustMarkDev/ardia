#[path = "../applescript_main_thread.rs"]
mod applescript_main_thread;
#[path = "../../common/macos.rs"]
pub(super) mod common;
#[path = "../hosted_input.rs"]
mod hosted_input;
#[path = "../native_popover_size.rs"]
mod native_popover_size;
#[path = "../native_windows.rs"]
mod native_windows;
#[path = "../password_popover.rs"]
mod password_popover;
#[path = "../quit_question_attached.rs"]
mod quit_question_attached;
#[path = "../webkit_exit_teardown.rs"]
mod webkit_exit_teardown;
#[path = "../webkit_native.rs"]
mod webkit_native;
#[path = "../webkit_tab_stores.rs"]
mod webkit_tab_stores;
#[path = "../window_layers.rs"]
mod window_layers;

pub(super) fn run() {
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
