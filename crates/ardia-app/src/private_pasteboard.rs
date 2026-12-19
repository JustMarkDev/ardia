use std::sync::OnceLock;

pub const GENERAL_NAME: &str = "Apple CFPasteboard general";

static PRIVATE_NAME: OnceLock<String> = OnceLock::new();

pub fn name_for_hidden_launch(background: bool, pid: u32) -> Option<String> {
    background.then(|| format!("dev.ardia.hidden.{pid}"))
}

pub fn private_name() -> Option<&'static str> {
    PRIVATE_NAME.get().map(String::as_str)
}

pub fn redirected(name: &str) -> Option<&'static str> {
    (name == GENERAL_NAME).then(private_name).flatten()
}

#[cfg_attr(target_os = "macos", path = "private_pasteboard/macos.rs")]
mod platform;

pub use platform::isolate;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hidden_launch_gets_a_private_board_named_for_its_process() {
        assert_eq!(name_for_hidden_launch(false, 7), None);
        assert_eq!(
            name_for_hidden_launch(true, 7).as_deref(),
            Some("dev.ardia.hidden.7")
        );
        assert_ne!(
            name_for_hidden_launch(true, 8),
            name_for_hidden_launch(true, 7)
        );
    }
}
