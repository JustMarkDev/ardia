use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use crate::bundle_icon::{Disk, IconProbe, disk_of_probe, probe_icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultDock {
    Reset,
    LeaveUsersIcon,
    BundleArtwork,
}

impl DefaultDock {
    const ALL: [DefaultDock; 3] = [
        DefaultDock::Reset,
        DefaultDock::LeaveUsersIcon,
        DefaultDock::BundleArtwork,
    ];

    pub fn at_launch(probe: &IconProbe, written: &[(String, String)]) -> Self {
        match disk_of_probe(probe, written) {
            Disk::None => DefaultDock::Reset,
            Disk::Foreign => DefaultDock::LeaveUsersIcon,
            Disk::Ours(_) | Disk::Damaged => DefaultDock::BundleArtwork,
        }
    }

    pub fn of_bundle(
        bundle: &Path,
        written: &[(String, String)],
        decodes: impl Fn(&[u8]) -> bool,
    ) -> Self {
        DefaultDock::at_launch(&probe_icon(bundle, decodes), written)
    }
}

#[derive(Default)]
pub struct DockDraws(AtomicU64);

impl DockDraws {
    pub const fn new() -> Self {
        DockDraws(AtomicU64::new(0))
    }

    pub fn begin(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn is_latest(&self, draw: u64) -> bool {
        self.0.load(Ordering::Acquire) == draw
    }
}

pub struct LaunchIcon(AtomicU8);

impl LaunchIcon {
    pub const fn before_launch() -> Self {
        LaunchIcon(AtomicU8::new(DefaultDock::Reset as u8))
    }

    pub fn note(&self, dock: DefaultDock) {
        self.0.store(dock as u8, Ordering::Relaxed);
    }

    pub fn note_shown(&self, id: &str) {
        if id != "default" {
            let _ = self.0.compare_exchange(
                DefaultDock::LeaveUsersIcon as u8,
                DefaultDock::BundleArtwork as u8,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
        }
    }

    pub fn for_default(&self) -> DefaultDock {
        let stored = self.0.load(Ordering::Relaxed);
        DefaultDock::ALL
            .into_iter()
            .find(|dock| *dock as u8 == stored)
            .unwrap_or(DefaultDock::Reset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launched_with(probe: IconProbe, written: &[(String, String)]) -> LaunchIcon {
        let launch = LaunchIcon::before_launch();
        launch.note(DefaultDock::at_launch(&probe, written));
        launch
    }

    #[test]
    fn a_dock_icon_drawn_off_the_main_thread_never_replaces_a_newer_one() {
        let draws = DockDraws::new();
        let tinted = draws.begin();
        assert!(draws.is_latest(tinted));
        let picked = draws.begin();
        assert!(
            !draws.is_latest(tinted),
            "a slow tinted draw that lands after a newer pick is dropped"
        );
        assert!(draws.is_latest(picked));
    }

    #[test]
    fn a_users_own_finder_icon_stays_in_the_dock_when_ardia_launches_on_default() {
        let ours = [("fp-plum".to_owned(), "plum".to_owned())];
        let launch = launched_with(IconProbe::Valid("fp-users".into()), &ours);
        assert_eq!(launch.for_default(), DefaultDock::LeaveUsersIcon);
        launch.note_shown("default");
        assert_eq!(launch.for_default(), DefaultDock::LeaveUsersIcon);
        assert_eq!(
            launched_with(IconProbe::Foreign, &[]).for_default(),
            DefaultDock::LeaveUsersIcon
        );
        assert_eq!(
            launched_with(IconProbe::Unreadable, &[]).for_default(),
            DefaultDock::LeaveUsersIcon
        );
    }

    #[test]
    fn a_pick_shown_over_the_users_icon_reverts_to_the_bundle_artwork_on_default() {
        let launch = launched_with(IconProbe::Valid("fp-users".into()), &[]);
        launch.note_shown("plum");
        assert_eq!(launch.for_default(), DefaultDock::BundleArtwork);
    }

    #[test]
    fn an_icon_ardia_wrote_or_left_damaged_is_replaced_by_the_bundle_artwork_on_default() {
        let ours = [("fp-plum".to_owned(), "plum".to_owned())];
        for probe in [
            IconProbe::Valid("fp-plum".into()),
            IconProbe::Damaged,
            IconProbe::BareFlag,
        ] {
            let launch = launched_with(probe, &ours);
            assert_eq!(launch.for_default(), DefaultDock::BundleArtwork);
            launch.note_shown("noir");
            assert_eq!(launch.for_default(), DefaultDock::BundleArtwork);
        }
    }

    #[test]
    fn a_bundle_without_a_finder_icon_resets_to_appkits_own_icon_on_default() {
        let launch = launched_with(IconProbe::None, &[]);
        assert_eq!(launch.for_default(), DefaultDock::Reset);
        launch.note_shown("plum");
        assert_eq!(launch.for_default(), DefaultDock::Reset);
        assert_eq!(
            LaunchIcon::before_launch().for_default(),
            DefaultDock::Reset
        );
    }
}
