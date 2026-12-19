use crate::updater::{Updater, channel_of_version, display_version};

#[test]
fn a_build_without_a_bundle_reports_the_ardia_version_and_its_channel() {
    let version = crate::cli::current_app_version();
    let state = Updater::new(true, false).state();
    assert!(!version.is_empty());
    assert_eq!(state.version, version);
    assert_eq!(state.display_version, display_version(&version));
    assert_eq!(state.channel, channel_of_version(&version));
    assert_eq!(Updater::build_channel(), channel_of_version(&version));
    assert!(!state.configured);
}
