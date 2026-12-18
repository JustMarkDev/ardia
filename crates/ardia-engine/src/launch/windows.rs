pub(super) fn append_features(args: &mut Vec<String>) {
    args.push("--enable-features=Canvas2dDeferredFlush".into());
}
