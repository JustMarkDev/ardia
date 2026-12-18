use super::PWA_NAVIGATION_CAPTURING;

pub(super) fn append_features(args: &mut Vec<String>) {
    args.push("--enable-features=AlignWakeUps,TimerSlackMac,Canvas2dDeferredFlush".into());
    args.push(format!("--disable-features={PWA_NAVIGATION_CAPTURING}"));
}
