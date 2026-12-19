use super::*;

#[test]
fn the_config_folder_follows_an_absolute_xdg_config_home_and_falls_back_to_home() {
    let home = Path::new("/home/someone");
    let fallback = Some(home.join(".config/ardia"));
    let flatpak = std::ffi::OsStr::new("/home/someone/.var/app/dev.ardia.Ardia/config");
    assert_eq!(
        user_config_dir(Some(flatpak), Some(home)),
        Some(Path::new(flatpak).join("ardia"))
    );
    assert_eq!(
        user_config_dir(Some(flatpak), None),
        Some(Path::new(flatpak).join("ardia"))
    );
    for config_home in [None, Some(""), Some("relative/config")] {
        let config_home = config_home.map(std::ffi::OsStr::new);
        assert_eq!(user_config_dir(config_home, Some(home)), fallback);
        assert_eq!(user_config_dir(config_home, None), None);
    }
    let data = Path::new("/scratch/data");
    assert_eq!(config_dir_for(data, true), data.join("config"));
}

#[test]
fn the_account_home_comes_from_the_system_when_home_is_unset() {
    let home = account_home().expect("the test account has a home folder");
    assert!(home.is_absolute());
    assert!(home.is_dir(), "{}", home.display());
}

#[test]
fn the_bundled_pin_reads_and_trusts_older_cli_builds() {
    let pin = bundled_pin();
    let text: serde_json::Value = serde_json::from_str(PIN_TEXT).unwrap();
    let built_here = text["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["name"] == "cli")
        .is_some_and(|plugin| plugin["artifacts"].get(PLATFORM_ARTIFACT).is_some());
    let Some(cli) = pin.iter().find(|e| e.name == "cli") else {
        assert!(
            !built_here,
            "the CLI has a {PLATFORM_ARTIFACT} build but isn't pinned"
        );
        return;
    };
    assert!(
        built_here,
        "the CLI is pinned without a {PLATFORM_ARTIFACT} build"
    );
    assert!(cli.trusts(&cli.sha256));
    assert!(cli.trusts(TRUSTED_HISTORY[2]));
    assert!(!cli.trusts(&"0".repeat(64)));
}

#[test]
fn an_intact_earlier_cli_install_stays_trusted_after_the_pin_moves_past_it() {
    use std::collections::BTreeMap;

    use crate::plugins::official::tree_pinned;
    use crate::plugins::v3::official::{Receipt, trusted_copy};

    let installed_previous = [
        (
            "0.8.0",
            "macos-arm64",
            "3d7b5617e192eca50149a556abf106514527e73e53bc870b24ee6df20faf6282",
        ),
        (
            "0.8.0",
            "linux-x64",
            "2b67d8785feb7237a85811007dc511fa5135f24c8eb377c28dad081345ae24c7",
        ),
        (
            "0.9.0",
            "macos-arm64",
            "7128c3a0b29a2d4171636ef99dd342a317301b7fd6ad949b7a95b3c02fe3beee",
        ),
        (
            "0.9.0",
            "linux-x64",
            "fafc2f9d3430a539963936c0358e26b03dfdfdbf4442523fa872139d81cdb75d",
        ),
    ];
    for (version, platform, artifact) in installed_previous {
        let catalog = parse_pin_for(PIN_TEXT, platform);
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("cli");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            format!(r#"{{"manifest":3,"id":"cli","version":"{version}"}}"#),
        )
        .unwrap();
        let digest = tree_pinned(&dir).unwrap().payload().to_owned();
        let receipts = BTreeMap::from([(
            "cli".to_owned(),
            Receipt {
                sha256: artifact.to_owned(),
                version: version.to_owned(),
                digest,
            },
        )]);
        assert!(
            trusted_copy(&catalog, &receipts, "cli", &dir).is_some(),
            "an intact {platform} Command Line {version} install is refused as tampered under the pinned {}",
            catalog
                .iter()
                .find(|entry| entry.name == "cli")
                .map_or("nothing", |entry| entry.version.as_str())
        );
    }
}

#[test]
fn every_platform_installs_a_plugin_folder_never_the_standalone_command() {
    let platforms = [
        "macos-arm64",
        "macos-x64",
        "linux-x64",
        "linux-arm64",
        "windows-x64",
        "windows-arm64",
    ];
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => panic!("unsupported plugin architecture {other}"),
    };
    assert_eq!(
        PLATFORM_ARTIFACT,
        format!("{}-{arch}", std::env::consts::OS)
    );
    let linux = parse_pin_for(PIN_TEXT, "linux-x64");
    assert!(
        linux.iter().any(|entry| entry.name == "cli"),
        "Command Line has a Linux x86_64 build to install"
    );
    let linux_arm64 = parse_pin_for(PIN_TEXT, "linux-arm64");
    assert!(
        linux_arm64.iter().any(|entry| entry.name == "cli"),
        "Command Line has a Linux arm64 build to install"
    );
    for platform in platforms {
        for entry in parse_pin_for(PIN_TEXT, platform) {
            let expected = format!("{}-plugin-{}-{platform}.tar.gz", entry.name, entry.version);
            assert_eq!(
                entry.file.as_deref(),
                Some(expected.as_str()),
                "{} pins {platform} to an archive that isn't its {}/ plugin folder",
                entry.name,
                entry.name
            );
            assert!(entry.v3, "{} {platform} is a manifest 3 plugin", entry.name);
        }
    }
}

#[test]
fn a_pinned_windows_plugin_folder_is_offered_with_its_release_url() {
    let mut doc: serde_json::Value = serde_json::from_str(PIN_TEXT).unwrap();
    let cli = doc["plugins"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|plugin| plugin["name"] == "cli")
        .unwrap();
    let version = cli["version"].as_str().unwrap().to_owned();
    let release = cli["release"].as_str().unwrap().to_owned();
    for platform in ["windows-x64", "windows-arm64"] {
        cli["artifacts"][platform] = serde_json::json!({
            "file": format!("cli-plugin-{version}-{platform}.tar.gz"),
            "sha256": "a".repeat(64),
        });
    }
    let text = doc.to_string();
    for platform in ["windows-x64", "windows-arm64"] {
        let entry = parse_pin_for(&text, platform)
            .into_iter()
            .find(|entry| entry.name == "cli")
            .unwrap_or_else(|| panic!("Command Line pinned for {platform} isn't offered there"));
        let expected = format!("{release}/cli-plugin-{version}-{platform}.tar.gz");
        assert_eq!(entry.url.as_deref(), Some(expected.as_str()));
        assert!(entry.v3 && entry.reserved_programs.iter().any(|p| p == "ardia"));
    }
}
