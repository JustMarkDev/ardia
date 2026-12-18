pub use ardia_content_rules::*;

#[cfg(target_os = "macos")]
pub mod extras;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod scripts;

#[cfg(not(target_os = "macos"))]
mod stub;

#[cfg(target_os = "macos")]
pub use mac::{
    attach, blocking_enabled, configure, forget_strict_passes, host_trusted, is_filtering,
    loads_waiting, pass_strict, settings_changed, start, state, strict_blocks, user_filters_text,
    when_ready,
};
#[cfg(not(target_os = "macos"))]
pub use stub::*;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::native_audit::assert_conforms(
            super::scripts::Lookup::class(),
            &[c"WKScriptMessageHandlerWithReply"],
        );
    }
}
