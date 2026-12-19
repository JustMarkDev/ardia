pub mod extras;
mod mac;
mod scripts;

pub use mac::{
    attach, blocking_enabled, configure, forget_strict_passes, host_trusted, is_filtering,
    loads_waiting, pass_strict, settings_changed, start, state, strict_blocks, user_filters_text,
    when_ready,
};

#[cfg(test)]
mod tests {
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::platform::native_audit::assert_conforms(
            super::scripts::Lookup::class(),
            &[c"WKScriptMessageHandlerWithReply"],
        );
    }
}
