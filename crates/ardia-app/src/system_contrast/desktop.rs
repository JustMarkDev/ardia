#![cfg(any(test, target_os = "linux"))]

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DesktopAccess {
    increase_contrast: bool,
    reduce_motion: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DesktopReadings {
    contrast: Option<u32>,
    reduced_motion: Option<u32>,
    gnome_animations: Option<bool>,
    kde_animation_factor: Option<f64>,
}

fn desktop_access(readings: DesktopReadings) -> DesktopAccess {
    let reduce_motion = match readings.reduced_motion {
        Some(value) => value == 1,
        None => {
            readings.gnome_animations == Some(false)
                || readings
                    .kde_animation_factor
                    .is_some_and(|factor| factor <= 0.0)
        }
    };
    DesktopAccess {
        increase_contrast: readings.contrast == Some(1),
        reduce_motion,
    }
}

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub(super) mod portal;

#[cfg(test)]
mod tests {
    use super::{DesktopAccess, DesktopReadings, desktop_access};

    #[test]
    fn follows_the_portals_own_reduced_motion_and_high_contrast() {
        let access = desktop_access(DesktopReadings {
            contrast: Some(1),
            reduced_motion: Some(1),
            gnome_animations: Some(true),
            ..DesktopReadings::default()
        });
        assert_eq!(
            access,
            DesktopAccess {
                increase_contrast: true,
                reduce_motion: true
            }
        );
    }

    #[test]
    fn the_portal_answer_wins_over_older_desktop_switches() {
        let access = desktop_access(DesktopReadings {
            reduced_motion: Some(0),
            gnome_animations: Some(false),
            kde_animation_factor: Some(0.0),
            ..DesktopReadings::default()
        });
        assert!(!access.reduce_motion);
    }

    #[test]
    fn older_gnome_and_kde_switches_still_turn_motion_down() {
        for readings in [
            DesktopReadings {
                gnome_animations: Some(false),
                ..DesktopReadings::default()
            },
            DesktopReadings {
                kde_animation_factor: Some(0.0),
                ..DesktopReadings::default()
            },
        ] {
            assert!(desktop_access(readings).reduce_motion, "{readings:?}");
        }
        assert!(
            !desktop_access(DesktopReadings {
                kde_animation_factor: Some(0.5),
                ..DesktopReadings::default()
            })
            .reduce_motion
        );
    }

    #[test]
    fn a_desktop_that_answers_nothing_keeps_full_motion_and_normal_contrast() {
        assert_eq!(
            desktop_access(DesktopReadings::default()),
            DesktopAccess::default()
        );
    }
}
