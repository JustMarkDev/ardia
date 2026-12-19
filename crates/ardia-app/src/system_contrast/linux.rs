use std::sync::Weak;

use ashpd::desktop::settings::{Namespace, Settings};
use futures_lite::StreamExt;

use super::desktop_contrast::{DesktopAccess, DesktopReadings, desktop_access};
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

fn access_from_settings(values: &std::collections::HashMap<String, Namespace>) -> DesktopAccess {
    let get = |group: &str, key: &str| values.get(group)?.get(key);
    desktop_access(DesktopReadings {
        contrast: get(APPEARANCE, "contrast").and_then(|v| u32::try_from(v).ok()),
        reduced_motion: get(APPEARANCE, "reduced-motion").and_then(|v| u32::try_from(v).ok()),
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
            ..crate::platform::system_contrast::display_options()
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
                log::info!("the desktop's contrast and motion settings weren't read: {problem}");
            }
        },
    );
    if let Err(problem) = started {
        log::warn!("couldn't watch the desktop's contrast and motion settings: {problem}");
    }
}
