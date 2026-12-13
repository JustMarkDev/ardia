use ardia_ui::host::UpdateChannel;
use ardia_update_core::UpdateCpu;

pub const MARKER_NAME: &str = "package-manager";
pub const DNF_REPOSITORY_FILE: &str = "/etc/yum.repos.d/ardia.repo";
pub const ZYPPER_REPOSITORY_FILE: &str = "/etc/zypp/repos.d/ardia.repo";
pub const HELPER_NAME: &str = "ardia-update";
pub const MAX_MARKER_BYTES: usize = 64;
pub const MAX_KIND_LINE: usize = 64;
pub const RELEASES_PAGE: &str = "https://github.com/ardia-browser/ardia/releases";
pub const OPEN_RELEASE_PAGE: &str = "Open Release Page";
pub(crate) const ARCH_INSTRUCTIONS: &str = match CPU {
    UpdateCpu::X64 => "https://ardia.dev/docs/linux#arch-linux",
    UpdateCpu::Arm64 => "https://ardia.dev/docs/linux#manual-arch-installs",
};
pub const LATER: &str = "Later";

pub(crate) const CPU: UpdateCpu = if cfg!(target_arch = "aarch64") {
    UpdateCpu::Arm64
} else {
    UpdateCpu::X64
};

pub fn manifest_name(version: &str) -> String {
    match CPU {
        UpdateCpu::X64 => format!("Ardia-{version}-linux-update.txt"),
        UpdateCpu::Arm64 => format!("Ardia-{version}-linux-arm64-update.txt"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpmRepositories {
    pub dnf: bool,
    pub zypper: bool,
}

impl RpmRepositories {
    pub const NONE: RpmRepositories = RpmRepositories {
        dnf: false,
        zypper: false,
    };
    pub const BOTH: RpmRepositories = RpmRepositories {
        dnf: true,
        zypper: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Rpm,
    Flatpak,
    Package,
}

impl PackageManager {
    pub fn offer_field(self) -> &'static str {
        match self {
            PackageManager::Pacman => "linux_update_offers_pacman",
            PackageManager::Rpm => "linux_update_offers_rpm",
            PackageManager::Flatpak => "linux_update_offers_flatpak",
            PackageManager::Package => "linux_update_offers_package",
        }
    }

    fn steps(self, nightly: bool, repositories: RpmRepositories) -> &'static str {
        match self {
            PackageManager::Pacman if CPU == UpdateCpu::Arm64 => {
                "On Arch Linux ARM, update ardia-bin manually with makepkg. Ardia's pacman repository is for x86-64."
            }
            PackageManager::Pacman => {
                "Update Ardia through pacman. If you haven't added Ardia's repository, see how to set it up or update manually."
            }
            PackageManager::Rpm if nightly => {
                "Ardia's rpm repository carries stable releases only: install this nightly's .rpm from its release page."
            }
            PackageManager::Rpm if repositories == RpmRepositories::BOTH => {
                "This .rpm added Ardia's repository: update with sudo dnf upgrade ardia, or sudo zypper update ardia on openSUSE."
            }
            PackageManager::Rpm if repositories.dnf => {
                "This .rpm added Ardia's repository: update with sudo dnf upgrade ardia."
            }
            PackageManager::Rpm if repositories.zypper => {
                "This .rpm added Ardia's repository: update with sudo zypper update ardia."
            }
            PackageManager::Rpm => {
                "Ardia's repository isn't set up or is turned off on this system, so dnf and zypper can't update this .rpm: install the new .rpm from its release page."
            }
            PackageManager::Flatpak => {
                "This Flatpak was installed from a .flatpak file, which flatpak update can't update: install the new .flatpak from its release page."
            }
            PackageManager::Package => {
                "Another package manager installed Ardia, so update it there, or download the new version from its release page."
            }
        }
    }
}

pub fn read_marker(text: Option<&[u8]>) -> PackageManager {
    let Some(text) = text.filter(|text| text.len() <= MAX_MARKER_BYTES) else {
        return PackageManager::Package;
    };
    let Ok(text) = std::str::from_utf8(text) else {
        return PackageManager::Package;
    };
    match text.strip_suffix('\n').unwrap_or(text) {
        "pacman" => PackageManager::Pacman,
        "rpm" => PackageManager::Rpm,
        "flatpak" => PackageManager::Flatpak,
        _ => PackageManager::Package,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Deb,
    Tarball,
    AppImage,
    Managed,
    Unsupported(String),
    HelperFailed,
}

pub fn read_kind(output: &str) -> InstallKind {
    let line = output
        .lines()
        .rev()
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.len() > MAX_KIND_LINE {
        return InstallKind::HelperFailed;
    }
    match line {
        "deb" => InstallKind::Deb,
        "tarball" => InstallKind::Tarball,
        "appimage" => InstallKind::AppImage,
        "managed" => InstallKind::Managed,
        _ => match line.strip_prefix("unsupported ") {
            Some(reason)
                if !reason.is_empty() && reason.bytes().all(|b| b.is_ascii_alphanumeric()) =>
            {
                InstallKind::Unsupported(reason.to_owned())
            }
            _ => InstallKind::HelperFailed,
        },
    }
}

pub fn repository_enabled(text: &str) -> bool {
    let mut in_ardia = false;
    let mut found = false;
    let mut enabled = true;
    for line in text.lines().map(str::trim) {
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_ardia = section.trim() == "ardia";
            found |= in_ardia;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if in_ardia && key.trim() == "enabled" {
            enabled = !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "off"
            );
        }
    }
    found && enabled
}

pub fn release_page(version: &str) -> String {
    format!("{RELEASES_PAGE}/tag/v{version}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateNotice {
    pub title: String,
    pub message: String,
    pub release_page: String,
    pub manager: Option<PackageManager>,
}

pub(crate) struct NoticeAction<'a> {
    label: &'static str,
    pub url: &'a str,
    pub count: &'static str,
}

impl UpdateNotice {
    pub(crate) fn action(&self) -> NoticeAction<'_> {
        if self.manager == Some(PackageManager::Pacman) {
            NoticeAction {
                label: "View Update Instructions",
                url: ARCH_INSTRUCTIONS,
                count: "linux_update_arch_instructions_opens",
            }
        } else {
            NoticeAction {
                label: OPEN_RELEASE_PAGE,
                url: &self.release_page,
                count: "linux_update_release_page_opens",
            }
        }
    }

    pub fn alert(&self) -> ardia_ui::alert::AlertSpec {
        use ardia_ui::primitives::controls::ButtonKind;
        let button = |label: &str, kind| ardia_ui::alert::AlertButton {
            label: label.to_owned().into(),
            kind,
        };
        ardia_ui::alert::AlertSpec {
            title: self.title.clone().into(),
            detail: self.message.clone().into(),
            buttons: vec![
                button(self.action().label, ButtonKind::Primary),
                button(LATER, ButtonKind::Plain),
            ],
            default: 0,
            cancel: 1,
        }
    }
}

pub fn offer(
    kind: &InstallKind,
    manager: PackageManager,
    repositories: RpmRepositories,
    shown_current: &str,
    version: &str,
    shown_version: &str,
) -> UpdateNotice {
    let managed = *kind == InstallKind::Managed;
    let nightly = crate::updater::channel_of_version(version) == UpdateChannel::Nightly;
    let steps = if managed {
        manager.steps(nightly, repositories)
    } else {
        "This copy of Ardia can't install updates by itself: download the new version from its release page."
    };
    UpdateNotice {
        title: format!("Ardia {shown_version} is available"),
        message: format!("You have Ardia {shown_current}. {steps}"),
        release_page: release_page(version),
        manager: managed.then_some(manager),
    }
}

pub fn install_failed(version: &str, shown_version: &str, reason: &str) -> UpdateNotice {
    let why = match reason {
        "polkit" => "Installing it needs administrator permission, and Ardia couldn't get it.",
        "busy" => "Another update was installing at the same time.",
        "timeout" => "Installing it took too long.",
        "missing" => "The installer couldn't read the downloaded update.",
        "signature" | "checksum" | "manifest" => {
            "The download didn't match the signed release, so it was thrown away."
        }
        _ => "The installer stopped before it finished.",
    };
    UpdateNotice {
        title: format!("Ardia {shown_version} didn't install"),
        message: format!("{why} You can install it from its release page."),
        release_page: release_page(version),
        manager: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANAGERS: [PackageManager; 4] = [
        PackageManager::Pacman,
        PackageManager::Rpm,
        PackageManager::Flatpak,
        PackageManager::Package,
    ];

    fn managed(
        manager: PackageManager,
        repositories: RpmRepositories,
        version: &str,
    ) -> UpdateNotice {
        offer(
            &InstallKind::Managed,
            manager,
            repositories,
            "0.2.51",
            version,
            "0.2.99",
        )
    }

    #[test]
    fn the_marker_names_only_the_managers_ardia_packages_for() {
        assert_eq!(read_marker(Some(b"pacman\n")), PackageManager::Pacman);
        assert_eq!(read_marker(Some(b"rpm\n")), PackageManager::Rpm);
        assert_eq!(read_marker(Some(b"flatpak")), PackageManager::Flatpak);
        assert_eq!(read_marker(None), PackageManager::Package);
        for junk in [
            &b""[..],
            b"\n",
            b"dpkg\n",
            b"Pacman\n",
            b" rpm\n",
            b"rpm\n\n",
            b"flatpak\r\n",
            b"flathub\n",
            b"export default \"pacman\";\n",
            b"\xff\xfe",
        ] {
            assert_eq!(read_marker(Some(junk)), PackageManager::Package, "{junk:?}");
        }
        let long = format!("pacman\n{}", " ".repeat(MAX_MARKER_BYTES));
        assert_eq!(read_marker(Some(long.as_bytes())), PackageManager::Package);
    }

    #[test]
    fn the_helper_line_reads_like_the_engine_reads_it() {
        assert_eq!(read_kind("managed\n"), InstallKind::Managed);
        assert_eq!(read_kind("noise\ndeb\n"), InstallKind::Deb);
        assert_eq!(read_kind("tarball"), InstallKind::Tarball);
        assert_eq!(read_kind("appimage\n"), InstallKind::AppImage);
        assert_eq!(
            read_kind("unsupported noHelper\n"),
            InstallKind::Unsupported("noHelper".into())
        );
        for junk in [
            "",
            "Managed",
            "managed ",
            "unsupported ",
            "unsupported no helper",
            "rpm",
        ] {
            assert_eq!(read_kind(junk), InstallKind::HelperFailed, "{junk:?}");
        }
        assert_eq!(
            read_kind(&format!("unsupported {}", "a".repeat(MAX_KIND_LINE))),
            InstallKind::HelperFailed
        );
    }

    #[test]
    fn only_managed_pacman_offers_open_the_arch_guide() {
        for version in ["0.2.99", "0.2.99-nightly.1"] {
            let notice = managed(PackageManager::Pacman, RpmRepositories::NONE, version);
            assert!(notice.message.contains("pacman"));
            assert!(!notice.message.contains("AUR"));
            if cfg!(target_arch = "aarch64") {
                assert!(notice.message.contains("makepkg"));
                assert_eq!(
                    notice.action().url,
                    "https://ardia.dev/docs/linux#manual-arch-installs"
                );
            } else {
                assert_eq!(
                    notice.action().url,
                    "https://ardia.dev/docs/linux#arch-linux"
                );
            }
            let alert = notice.alert();
            assert_eq!(alert.buttons[0].label.as_ref(), "View Update Instructions");
            assert_eq!(alert.buttons[1].label.as_ref(), LATER);
            assert_eq!((alert.default, alert.cancel), (0, 1));

            let unknown = offer(
                &InstallKind::HelperFailed,
                PackageManager::Pacman,
                RpmRepositories::NONE,
                "0.2.51",
                version,
                version,
            );
            assert_eq!(unknown.action().url, release_page(version));
            assert_eq!(unknown.alert().buttons[0].label.as_ref(), OPEN_RELEASE_PAGE);
        }
    }

    #[test]
    fn each_manager_gets_its_own_steps() {
        let rpm = managed(PackageManager::Rpm, RpmRepositories::BOTH, "0.2.99");
        assert!(rpm.message.contains("sudo dnf upgrade ardia"));
        assert!(rpm.message.contains("sudo zypper update ardia"));
        let dnf_only = managed(
            PackageManager::Rpm,
            RpmRepositories {
                dnf: true,
                zypper: false,
            },
            "0.2.99",
        );
        assert!(dnf_only.message.contains("sudo dnf upgrade ardia"));
        assert!(!dnf_only.message.contains("zypper"));
        let zypper_only = managed(
            PackageManager::Rpm,
            RpmRepositories {
                dnf: false,
                zypper: true,
            },
            "0.2.99",
        );
        assert!(zypper_only.message.contains("sudo zypper update ardia"));
        assert!(!zypper_only.message.contains("dnf"));
        let no_repository = managed(PackageManager::Rpm, RpmRepositories::NONE, "0.2.99");
        assert!(no_repository.message.contains("repository isn't set up"));
        let rpm_nightly = managed(
            PackageManager::Rpm,
            RpmRepositories::BOTH,
            "0.2.99-nightly.1",
        );
        assert!(rpm_nightly.message.contains("stable releases only"));
        assert!(!rpm_nightly.message.contains("sudo dnf"));
        assert!(
            managed(PackageManager::Flatpak, RpmRepositories::NONE, "0.2.99")
                .message
                .contains("new .flatpak")
        );
        for manager in MANAGERS {
            let notice = managed(manager, RpmRepositories::BOTH, "0.2.99");
            assert_eq!(notice.title, "Ardia 0.2.99 is available");
            assert!(notice.message.starts_with("You have Ardia 0.2.51. "));
            if manager != PackageManager::Pacman {
                assert_eq!(notice.action().url, format!("{RELEASES_PAGE}/tag/v0.2.99"));
                assert_eq!(notice.alert().buttons[0].label.as_ref(), OPEN_RELEASE_PAGE);
            }
            assert_eq!(notice.manager, Some(manager));
        }
        let unsupported = offer(
            &InstallKind::Unsupported("noPkexec".into()),
            PackageManager::Rpm,
            RpmRepositories::BOTH,
            "0.2.51",
            "0.2.99",
            "0.2.99",
        );
        assert_eq!(unsupported.manager, None);
        assert!(
            unsupported
                .message
                .contains("can't install updates by itself")
        );
    }

    #[test]
    fn a_command_is_named_only_where_its_channel_exists() {
        for version in ["0.2.99", "0.2.99-nightly.1"] {
            for manager in MANAGERS {
                for (dnf, zypper) in [(false, false), (true, false), (false, true), (true, true)] {
                    let repositories = RpmRepositories { dnf, zypper };
                    let notice = managed(manager, repositories, version);
                    let text = format!("{} {}", notice.title, notice.message);
                    for never in [
                        "yay",
                        "paru",
                        "-Syu",
                        "run flatpak update",
                        "flatpak update dev",
                    ] {
                        assert!(!text.contains(never), "{never:?} in {text:?}");
                    }
                    let rpm_stable = manager == PackageManager::Rpm && !version.contains("nightly");
                    assert_eq!(text.contains("sudo dnf"), rpm_stable && dnf, "{text:?}");
                    assert_eq!(
                        text.contains("sudo zypper"),
                        rpm_stable && zypper,
                        "{text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_an_enabled_ardia_repository_gets_the_repository_steps() {
        let shipped = include_str!("../../../scripts/linux/rpm/ardia.repo");
        let zypper = include_str!("../../../scripts/linux/rpm/ardia-zypper.repo");
        assert!(repository_enabled(shipped));
        assert!(repository_enabled(zypper));
        for turned_off in ["enabled=0", "enabled = 0", "enabled=false", "enabled=No"] {
            let edited = shipped.replace("enabled=1", turned_off);
            assert!(!repository_enabled(&edited), "{turned_off}");
        }
        assert!(repository_enabled(
            "[ardia]\nbaseurl=https://ardia.dev/rpm/stable/\n"
        ));
        assert!(!repository_enabled(
            "[ardia]\nenabled=1\nenabled=0\n[other]\nenabled=1\n"
        ));
        assert!(repository_enabled(
            "[other]\nenabled=0\n[ardia]\nenabled=1\n"
        ));
        assert!(!repository_enabled("[other]\nenabled=1\n"));
        assert!(!repository_enabled(""));
    }

    #[test]
    fn a_notice_becomes_an_alert_with_later_as_its_cancel() {
        let offered = managed(PackageManager::Rpm, RpmRepositories::BOTH, "0.2.99");
        let alert = offered.alert();
        assert_eq!(alert.title.as_ref(), offered.title);
        assert_eq!(alert.detail.as_ref(), offered.message);
        let labels: Vec<&str> = alert.buttons.iter().map(|b| b.label.as_ref()).collect();
        assert_eq!(labels, [OPEN_RELEASE_PAGE, LATER]);
        assert_eq!((alert.default, alert.cancel), (0, 1));
    }

    #[test]
    fn a_failed_install_says_why_and_offers_its_release_page() {
        let polkit = install_failed("0.2.99", "0.2.99", "polkit");
        assert_eq!(polkit.title, "Ardia 0.2.99 didn't install");
        assert!(polkit.message.contains("administrator permission"));
        assert_eq!(polkit.action().url, format!("{RELEASES_PAGE}/tag/v0.2.99"));
        assert!(
            install_failed("0.2.99", "0.2.99", "checksum")
                .message
                .contains("thrown away")
        );
        assert!(
            install_failed("0.2.99", "0.2.99", "missing")
                .message
                .contains("couldn't read the downloaded update")
        );
        assert!(
            install_failed("0.2.99", "0.2.99", "install")
                .message
                .contains("stopped before it finished")
        );
    }

    #[test]
    fn offers_are_counted_per_manager() {
        let fields: Vec<&str> = MANAGERS.iter().map(|m| m.offer_field()).collect();
        assert_eq!(
            fields,
            [
                "linux_update_offers_pacman",
                "linux_update_offers_rpm",
                "linux_update_offers_flatpak",
                "linux_update_offers_package"
            ]
        );
    }
}
