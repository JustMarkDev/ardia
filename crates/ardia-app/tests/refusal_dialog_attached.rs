#[cfg_attr(
    not(all(any(target_os = "linux", windows), feature = "attached-harness")),
    path = "common/skipped_refusal.rs"
)]
mod refusal_dialog;

fn main() {
    refusal_dialog::run();
}
