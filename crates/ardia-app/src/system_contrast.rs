use std::sync::Arc;

use gpui::App;

use crate::coordinator::{AppCoordinator, ShellEffect};

fn display_options() -> ardia_ui::look::DisplayOptions {
    ardia_ui::look::DisplayOptions {
        increase_contrast: increase_contrast(),
        reduce_transparency: reduce_transparency(),
    }
}

pub fn install(cx: &mut App, coordinator: &Arc<AppCoordinator>) {
    #[cfg(target_os = "linux")]
    desktop::portal::follow(Arc::downgrade(coordinator));
    let weak = Arc::downgrade(coordinator);
    observe(move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.effect(ShellEffect::DisplayOptions(display_options()));
            coordinator.effect(ShellEffect::SystemReduceMotion(reduce_motion()));
        }
    });
    display_options().apply(cx);
    cx.set_reduce_motion(reduce_motion());
}

#[cfg(target_os = "macos")]
fn increase_contrast() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldIncreaseContrast] }
}

#[cfg(not(target_os = "macos"))]
fn increase_contrast() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn reduce_transparency() -> bool {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    unsafe { objc2::msg_send![&*workspace, accessibilityDisplayShouldReduceTransparency] }
}

#[cfg(not(target_os = "macos"))]
fn reduce_transparency() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn reduce_motion() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceMotion] }
}

#[cfg(not(target_os = "macos"))]
fn reduce_motion() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn observe(changed: impl Fn() + 'static) {
    use crate::note_center::{Center, Queue, observe_forever};
    let block =
        block2::RcBlock::new(move |_: std::ptr::NonNull<objc2::runtime::AnyObject>| changed());
    observe_forever(
        Center::Workspace,
        "NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification",
        Queue::Main,
        &block,
    );
}

#[cfg(not(target_os = "macos"))]
fn observe(_changed: impl Fn() + 'static) {}

#[cfg(any(target_os = "linux", test))]
mod desktop {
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
    pub(super) mod portal {
        use std::sync::Weak;

        use ashpd::desktop::settings::{Namespace, Settings};
        use futures_lite::StreamExt;

        use super::{DesktopAccess, DesktopReadings, desktop_access};
        use crate::coordinator::{AppCoordinator, ShellEffect};

        const APPEARANCE: &str = "org.freedesktop.appearance";
        const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
        const KDE_GLOBALS: &str = "org.kde.kdeglobals.KDE";

        async fn read(settings: &Settings) -> ashpd::Result<DesktopAccess> {
            let values = settings
                .read_all(&[APPEARANCE, GNOME_INTERFACE, KDE_GLOBALS])
                .await?;
            Ok(access_from_settings(&values))
        }

        fn access_from_settings(
            values: &std::collections::HashMap<String, Namespace>,
        ) -> DesktopAccess {
            let get = |group: &str, key: &str| values.get(group)?.get(key);
            desktop_access(DesktopReadings {
                contrast: get(APPEARANCE, "contrast").and_then(|v| u32::try_from(v).ok()),
                reduced_motion: get(APPEARANCE, "reduced-motion")
                    .and_then(|v| u32::try_from(v).ok()),
                gnome_animations: get(GNOME_INTERFACE, "enable-animations")
                    .and_then(|v| bool::try_from(v).ok()),
                kde_animation_factor: get(KDE_GLOBALS, "AnimationDurationFactor").and_then(|v| {
                    f64::try_from(v)
                        .ok()
                        .or_else(|| <&str>::try_from(v).ok()?.trim().parse().ok())
                }),
            })
        }

        #[test]
        fn plasma_reports_the_animation_factor_as_text() {
            use ashpd::zvariant::{OwnedValue, Str};
            let ns = Namespace::from([(
                "AnimationDurationFactor".into(),
                OwnedValue::from(Str::from(" 0 ")),
            )]);
            let settings = std::collections::HashMap::from([(KDE_GLOBALS.into(), ns)]);
            assert!(access_from_settings(&settings).reduce_motion);
        }

        #[test]
        fn portal_values_override_gnome_motion_and_report_contrast() {
            use ashpd::zvariant::OwnedValue;
            let gnome = Namespace::from([("enable-animations".into(), OwnedValue::from(false))]);
            let mut settings = std::collections::HashMap::from([(GNOME_INTERFACE.into(), gnome)]);
            assert!(access_from_settings(&settings).reduce_motion);
            settings.insert(
                APPEARANCE.into(),
                Namespace::from([
                    ("contrast".into(), OwnedValue::from(1_u32)),
                    ("reduced-motion".into(), OwnedValue::from(0_u32)),
                ]),
            );
            let access = access_from_settings(&settings);
            assert!(access.increase_contrast);
            assert!(!access.reduce_motion);
        }

        fn send(coordinator: &Weak<AppCoordinator>, access: DesktopAccess) -> bool {
            let Some(coordinator) = coordinator.upgrade() else {
                return false;
            };
            coordinator.effect(ShellEffect::DisplayOptions(
                ardia_ui::look::DisplayOptions {
                    increase_contrast: access.increase_contrast,
                    reduce_transparency: crate::system_contrast::reduce_transparency(),
                },
            ));
            coordinator.effect(ShellEffect::SystemReduceMotion(access.reduce_motion));
            true
        }

        async fn listen(coordinator: Weak<AppCoordinator>) -> ashpd::Result<()> {
            let settings = Settings::new().await?;
            let mut changes = settings.receive_setting_changed().await?;
            let mut last = read(&settings).await?;
            if !send(&coordinator, last) {
                return Ok(());
            }
            while let Some(change) = changes.next().await {
                if !matches!(
                    (change.namespace(), change.key()),
                    (APPEARANCE, "contrast" | "reduced-motion")
                        | (GNOME_INTERFACE, "enable-animations")
                        | (KDE_GLOBALS, "AnimationDurationFactor")
                ) {
                    continue;
                }
                let Ok(access) = read(&settings).await else {
                    continue;
                };
                if access != last {
                    last = access;
                    if !send(&coordinator, access) {
                        break;
                    }
                }
            }
            Ok(())
        }

        pub(crate) fn follow(coordinator: Weak<AppCoordinator>) {
            let started = crate::counted::thread_under(
                "desktop-accessibility",
                crate::counted::token(),
                move || {
                    if let Err(problem) = async_io::block_on(listen(coordinator)) {
                        log::info!(
                            "the desktop's contrast and motion settings weren't read: {problem}"
                        );
                    }
                },
            );
            if let Err(problem) = started {
                log::warn!("couldn't watch the desktop's contrast and motion settings: {problem}");
            }
        }
    }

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
}
