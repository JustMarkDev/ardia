mod catalog;
pub mod commands;
pub mod matrix;
pub mod scopes;

pub const CONTRACT_API_VERSION: u32 = 1;

pub use commands::{
    COMMANDS, CommandError, CommandSpec, FieldType, HostModuleId, ParamSpec, authorize_command,
    commands_for_platform, find_command, validate_command_catalog, validate_params,
};
pub use matrix::{
    CapabilitySupport, CompatibilityReport, check_manifest_for_platform,
    effective_grants_for_platform, support_for,
};
pub use scopes::{
    BlastRadius, CapabilityKind, ManifestCapabilities, PermissionScope, PluginCapability,
    PluginCapabilitySet, required_capabilities,
};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::features::Platform;

    use super::*;

    #[test]
    fn capability_keys_round_trip_and_are_unique() {
        assert_eq!(PluginCapability::ALL.len(), 25);
        for (index, &capability) in PluginCapability::ALL.iter().enumerate() {
            assert_eq!(capability as usize, index);
            let key = capability.key();
            assert_ne!(key, "");
            assert_ne!(capability.title(), "");
            assert_eq!(PluginCapability::from_key(key), Some(capability));
            for &other in PluginCapability::ALL.iter().skip(index + 1) {
                assert_ne!(other.key(), key);
            }
        }
        assert_eq!(PluginCapability::from_key("unknownCapability"), None);
    }

    #[test]
    fn capability_set_operations_and_full_access_expansion() {
        let mut set = PluginCapabilitySet::empty();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
        assert!(set.insert(PluginCapability::Tabs));
        assert!(!set.insert(PluginCapability::Tabs));
        assert!(set.contains(PluginCapability::Tabs));
        assert_eq!(set.len(), 1);
        assert!(set.remove(PluginCapability::Tabs));
        assert!(!set.remove(PluginCapability::Tabs));
        assert!(set.is_empty());

        let always = PluginCapabilitySet::empty().expand_implied();
        assert!(always.contains(PluginCapability::Storage));
        assert!(always.contains(PluginCapability::Theme));
        assert!(!always.contains(PluginCapability::Tabs));

        let full = PluginCapabilitySet::single(PluginCapability::FullAccess).expand_implied();
        assert!(full.contains(PluginCapability::Tabs));
        assert!(full.contains(PluginCapability::Process));
        assert!(full.contains(PluginCapability::Fs));
        assert!(full.contains(PluginCapability::Net));
        assert!(full.contains(PluginCapability::Cdp));
        assert!(full.contains(PluginCapability::Engine));
        assert!(!full.contains(PluginCapability::PrivateWindows));
        assert!(!full.contains(PluginCapability::Extensions));
        assert!(!full.contains(PluginCapability::Programs));
    }

    #[test]
    fn manifest_compatibility_varies_by_platform_and_api_version() {
        let portable = ManifestCapabilities::new(
            PluginCapabilitySet::single(PluginCapability::Tabs)
                .with(PluginCapability::Chrome)
                .with(PluginCapability::Net),
        );
        let desktop_report = check_manifest_for_platform(&portable, Platform::Desktop);
        assert!(desktop_report.is_compatible());
        assert_eq!(desktop_report.adapted.len(), 0);

        for mobile in [Platform::Ios, Platform::Android] {
            let report = check_manifest_for_platform(&portable, mobile);
            assert!(report.is_compatible());
            assert!(
                report
                    .adapted
                    .iter()
                    .any(|(cap, _)| *cap == PluginCapability::Chrome)
            );
            assert_eq!(report.unsupported.len(), 0);
        }

        let desktop_only = ManifestCapabilities::new(
            PluginCapabilitySet::single(PluginCapability::Process)
                .with(PluginCapability::Cdp)
                .with(PluginCapability::Fs),
        );
        assert!(check_manifest_for_platform(&desktop_only, Platform::Desktop).is_compatible());
        for mobile in [Platform::Ios, Platform::Android] {
            let report = check_manifest_for_platform(&desktop_only, mobile);
            assert!(!report.is_compatible());
            assert_eq!(report.unsupported.len(), 3);
        }

        let bad_version = portable.with_api_version(CONTRACT_API_VERSION + 1);
        assert!(!check_manifest_for_platform(&bad_version, Platform::Desktop).is_compatible());
    }

    #[test]
    fn command_catalog_invariants_hold() {
        assert_eq!(validate_command_catalog(), Ok(()));
        assert_eq!(
            commands_for_platform(Platform::Desktop).len(),
            COMMANDS.len()
        );
        let ios_commands = commands_for_platform(Platform::Ios);
        let android_commands = commands_for_platform(Platform::Android);
        assert_eq!(ios_commands.len(), android_commands.len());
        assert_ne!(ios_commands.len(), 0);
        assert!(ios_commands.len() < COMMANDS.len());
        assert!(ios_commands.iter().all(|command| !command.desktop_only));
    }

    #[test]
    fn authorize_command_enforces_platform_and_capabilities() {
        let storage_ok = authorize_command(
            "storage.set",
            PluginCapabilitySet::empty(),
            Platform::Ios,
            &json!({ "key": "k", "value": "v" }),
        );
        assert!(storage_ok.is_ok());

        let missing_cap = authorize_command(
            "tabs.open",
            PluginCapabilitySet::empty(),
            Platform::Android,
            &json!({ "url": "https://example.com" }),
        );
        assert_eq!(
            missing_cap,
            Err(CommandError::MissingCapabilities {
                command: "tabs.open",
                missing: PluginCapabilitySet::single(PluginCapability::Tabs),
            })
        );

        let granted_tabs = PluginCapabilitySet::single(PluginCapability::Tabs);
        let tab_open_ok = authorize_command(
            "tabs.open",
            granted_tabs,
            Platform::Ios,
            &json!({ "url": "https://example.com", "active": true }),
        );
        assert!(tab_open_ok.is_ok());

        let desktop_only_on_mobile =
            authorize_command("tabs.layout", granted_tabs, Platform::Ios, &json!({}));
        assert!(matches!(
            desktop_only_on_mobile,
            Err(CommandError::UnsupportedOnPlatform {
                command: "tabs.layout",
                platform: Platform::Ios,
                ..
            })
        ));

        let cdp_on_mobile = authorize_command(
            "cdp.attach",
            PluginCapabilitySet::single(PluginCapability::Cdp),
            Platform::Android,
            &json!({ "tabId": "t1" }),
        );
        assert!(matches!(
            cdp_on_mobile,
            Err(CommandError::UnsupportedOnPlatform {
                command: "cdp.attach",
                platform: Platform::Android,
                ..
            })
        ));

        let cdp_on_desktop = authorize_command(
            "cdp.attach",
            PluginCapabilitySet::single(PluginCapability::Cdp),
            Platform::Desktop,
            &json!({ "tabId": "t1" }),
        );
        assert!(cdp_on_desktop.is_ok());
    }

    #[test]
    fn authorize_command_validates_params_and_unknown_commands() {
        let granted_tabs = PluginCapabilitySet::single(PluginCapability::Tabs);

        let missing_param =
            authorize_command("tabs.open", granted_tabs, Platform::Desktop, &json!({}));
        assert_eq!(
            missing_param,
            Err(CommandError::MissingParam {
                command: "tabs.open",
                param: "url",
            })
        );

        let wrong_type = authorize_command(
            "tabs.open",
            granted_tabs,
            Platform::Desktop,
            &json!({ "url": 42 }),
        );
        assert_eq!(
            wrong_type,
            Err(CommandError::InvalidParamType {
                command: "tabs.open",
                param: "url",
                expected: FieldType::String,
            })
        );

        let unknown_param = authorize_command(
            "tabs.list",
            granted_tabs,
            Platform::Desktop,
            &json!({ "extra": true }),
        );
        assert_eq!(
            unknown_param,
            Err(CommandError::UnknownParam {
                command: "tabs.list",
                param: "extra".to_owned(),
            })
        );

        let invalid_params_root =
            authorize_command("tabs.list", granted_tabs, Platform::Desktop, &json!([]));
        assert_eq!(
            invalid_params_root,
            Err(CommandError::InvalidParamsType {
                command: "tabs.list",
            })
        );

        let unknown_command = authorize_command(
            "unknown.action",
            PluginCapabilitySet::all(),
            Platform::Desktop,
            &json!({}),
        );
        assert_eq!(
            unknown_command,
            Err(CommandError::UnknownCommand {
                command: "unknown.action".to_owned(),
            })
        );
    }

    #[test]
    fn every_permission_scope_maps_to_non_empty_capabilities() {
        let scopes = [
            PermissionScope::Storage,
            PermissionScope::Theme,
            PermissionScope::TabsRead,
            PermissionScope::TabsWrite,
            PermissionScope::TabsLayout,
            PermissionScope::PrivateTabs,
            PermissionScope::BookmarksRead,
            PermissionScope::HistoryRead,
            PermissionScope::SpacesRead,
            PermissionScope::BrowserStateRead,
            PermissionScope::Network,
            PermissionScope::Secrets,
            PermissionScope::Clipboard,
            PermissionScope::Chrome,
            PermissionScope::ChromeOverride,
            PermissionScope::WindowManagement,
            PermissionScope::DevTools,
            PermissionScope::Subprocess,
            PermissionScope::FileSystem,
            PermissionScope::EngineServices,
        ];
        for scope in scopes {
            assert!(!required_capabilities(scope).is_empty());
        }
        assert!(
            required_capabilities(PermissionScope::PrivateTabs)
                .contains(PluginCapability::PrivateWindows)
        );
        assert!(
            required_capabilities(PermissionScope::ChromeOverride)
                .contains(PluginCapability::UiOverrides)
        );
    }

    fn sample_value(field_type: FieldType) -> serde_json::Value {
        match field_type {
            FieldType::String => json!("sample"),
            FieldType::Integer => json!(1),
            FieldType::Boolean => json!(true),
            FieldType::StringArray => json!(["a", "b"]),
            FieldType::Object => json!({ "k": "v" }),
        }
    }

    fn wrong_value(field_type: FieldType) -> serde_json::Value {
        match field_type {
            FieldType::String => json!(123),
            FieldType::Integer => json!("not-an-int"),
            FieldType::Boolean => json!("not-a-bool"),
            FieldType::StringArray => json!([1, 2]),
            FieldType::Object => json!(["not-an-object"]),
        }
    }

    fn valid_params_for(spec: &CommandSpec) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        for param in spec.params {
            map.insert(param.name.to_owned(), sample_value(param.field_type));
        }
        serde_json::Value::Object(map)
    }

    #[test]
    fn every_capability_across_every_platform_is_well_formed() {
        for capability in PluginCapability::ALL {
            assert_eq!(
                support_for(capability, Platform::Desktop),
                CapabilitySupport::Supported
            );
            assert!(!support_for(capability, Platform::Desktop).is_unsupported());
            let ios = support_for(capability, Platform::Ios);
            let android = support_for(capability, Platform::Android);
            assert_eq!(ios, android);
            for support in [ios, android] {
                assert_eq!(support.is_available(), !support.is_unsupported());
                match support {
                    CapabilitySupport::Supported => {}
                    CapabilitySupport::Adapted { note } => assert_ne!(note, ""),
                    CapabilitySupport::Unsupported { reason } => assert_ne!(reason, ""),
                }
            }
            let manifest = ManifestCapabilities::new(PluginCapabilitySet::single(capability));
            assert!(manifest.has(capability));
            assert!(manifest.highest_blast_radius() >= capability.blast_radius());
        }
    }

    #[test]
    fn every_command_across_every_platform_and_grant_state() {
        let always = PluginCapabilitySet::always_available();
        for spec in COMMANDS {
            let valid = valid_params_for(spec);
            for platform in [Platform::Desktop, Platform::Ios, Platform::Android] {
                let result = authorize_command(spec.id, spec.required_set(), platform, &valid);
                if spec.is_available_on(platform) {
                    assert_eq!(result, Ok(spec), "{} on {platform:?}", spec.id);
                } else {
                    assert!(
                        matches!(result, Err(CommandError::UnsupportedOnPlatform { .. })),
                        "{} on {platform:?}",
                        spec.id
                    );
                }
            }
            for &cap in spec.required_capabilities {
                if always.contains(cap) {
                    continue;
                }
                let reduced = spec.required_set().without(cap);
                let denied = authorize_command(spec.id, reduced, Platform::Desktop, &valid);
                assert_eq!(
                    denied,
                    Err(CommandError::MissingCapabilities {
                        command: spec.id,
                        missing: PluginCapabilitySet::single(cap),
                    })
                );
            }
        }
    }

    #[test]
    fn every_command_param_validation_rejects_bad_inputs() {
        for spec in COMMANDS {
            let grant = spec.required_set();
            assert_eq!(
                authorize_command(spec.id, grant, Platform::Desktop, &json!("bad")),
                Err(CommandError::InvalidParamsType { command: spec.id })
            );
            assert_eq!(
                authorize_command(spec.id, grant, Platform::Desktop, &json!({ "__extra": 1 })),
                Err(CommandError::UnknownParam {
                    command: spec.id,
                    param: "__extra".to_owned(),
                })
            );
            for param in spec.params {
                let mut invalid = valid_params_for(spec);
                if let Some(map) = invalid.as_object_mut() {
                    map.insert(param.name.to_owned(), wrong_value(param.field_type));
                }
                assert_eq!(
                    authorize_command(spec.id, grant, Platform::Desktop, &invalid),
                    Err(CommandError::InvalidParamType {
                        command: spec.id,
                        param: param.name,
                        expected: param.field_type,
                    })
                );
                if param.required {
                    let mut missing = valid_params_for(spec);
                    if let Some(map) = missing.as_object_mut() {
                        map.remove(param.name);
                    }
                    assert_eq!(
                        authorize_command(spec.id, grant, Platform::Desktop, &missing),
                        Err(CommandError::MissingParam {
                            command: spec.id,
                            param: param.name,
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn bitset_algebraic_laws_hold_across_sample_sets() {
        let samples = [
            PluginCapabilitySet::empty(),
            PluginCapabilitySet::always_available(),
            PluginCapabilitySet::all(),
            PluginCapabilitySet::single(PluginCapability::Tabs),
            PluginCapabilitySet::single(PluginCapability::Net).with(PluginCapability::Secrets),
            PluginCapabilitySet::single(PluginCapability::Process).with(PluginCapability::Cdp),
            PluginCapabilitySet::single(PluginCapability::FullAccess),
        ];
        for &a in &samples {
            assert_eq!(a.union(a), a);
            assert_eq!(a.intersection(a), a);
            assert_eq!(a.union(PluginCapabilitySet::empty()), a);
            assert_eq!(a.intersection(PluginCapabilitySet::all()), a);
            assert!(a.difference(a).is_empty());
            assert!(a.contains_all(a));
            let rebuilt: PluginCapabilitySet = a.iter().collect();
            assert_eq!(rebuilt, a);
            assert_eq!(rebuilt.bits(), a.bits());
            for &b in &samples {
                assert_eq!(a.union(b), b.union(a));
                assert_eq!(a.intersection(b), b.intersection(a));
                assert!(a.union(b).contains_all(a));
                assert!(a.union(b).contains_all(b));
                assert!(a.contains_all(a.intersection(b)));
                assert!(a.difference(b).intersection(b).is_empty());
                for &c in &samples {
                    assert_eq!(a.union(b).union(c), a.union(b.union(c)));
                    assert_eq!(
                        a.intersection(b).intersection(c),
                        a.intersection(b.intersection(c))
                    );
                }
            }
        }
    }

    #[test]
    fn private_context_and_blast_radius_progression_hold() {
        let full_only = PluginCapabilitySet::single(PluginCapability::FullAccess).expand_implied();
        assert!(!full_only.contains_all(required_capabilities(PermissionScope::PrivateTabs)));
        let full_with_private = full_only.with(PluginCapability::PrivateWindows);
        assert!(
            full_with_private.contains_all(required_capabilities(PermissionScope::PrivateTabs))
        );

        let tiers = [
            (PluginCapability::Storage, BlastRadius::Minimal),
            (PluginCapability::Tabs, BlastRadius::BrowserReadWrite),
            (PluginCapability::Secrets, BlastRadius::SensitiveData),
            (PluginCapability::Net, BlastRadius::PageAndNetwork),
            (PluginCapability::Process, BlastRadius::SystemControl),
        ];
        let mut accumulated = PluginCapabilitySet::empty();
        for (capability, expected) in tiers {
            accumulated.insert(capability);
            let manifest = ManifestCapabilities::new(accumulated);
            assert_eq!(manifest.highest_blast_radius(), expected);
        }
    }

    #[test]
    fn unsupported_grants_and_full_access_stay_consistent_across_platforms() {
        let full = PluginCapabilitySet::single(PluginCapability::FullAccess);
        let full_manifest = ManifestCapabilities::new(full);
        assert!(check_manifest_for_platform(&full_manifest, Platform::Desktop).is_compatible());
        assert!(
            authorize_command(
                "tabs.open",
                full,
                Platform::Desktop,
                &json!({ "url": "https://example.com" })
            )
            .is_ok()
        );
        assert!(
            authorize_command(
                "cdp.attach",
                full,
                Platform::Desktop,
                &json!({ "tabId": "t1" })
            )
            .is_ok()
        );

        let mixed = PluginCapabilitySet::single(PluginCapability::Tabs)
            .with(PluginCapability::FullAccess)
            .with(PluginCapability::Process)
            .with(PluginCapability::Cdp);
        let mixed_manifest = ManifestCapabilities::new(mixed);

        for mobile in [Platform::Ios, Platform::Android] {
            let full_report = check_manifest_for_platform(&full_manifest, mobile);
            assert!(!full_report.is_compatible());
            assert!(
                full_report
                    .unsupported
                    .iter()
                    .any(|(cap, _)| *cap == PluginCapability::FullAccess)
            );
            assert_eq!(
                effective_grants_for_platform(full, mobile),
                PluginCapabilitySet::always_available()
            );
            assert_eq!(
                authorize_command(
                    "tabs.open",
                    full,
                    mobile,
                    &json!({ "url": "https://example.com" })
                ),
                Err(CommandError::MissingCapabilities {
                    command: "tabs.open",
                    missing: PluginCapabilitySet::single(PluginCapability::Tabs),
                })
            );
            assert!(authorize_command("storage.get", full, mobile, &json!({ "key": "k" })).is_ok());

            let mixed_report = check_manifest_for_platform(&mixed_manifest, mobile);
            assert!(!mixed_report.is_compatible());
            let effective_mixed = effective_grants_for_platform(mixed, mobile);
            assert!(effective_mixed.contains(PluginCapability::Tabs));
            assert!(!effective_mixed.contains(PluginCapability::Net));
            for (unsupported_cap, _) in &mixed_report.unsupported {
                assert!(!effective_mixed.contains(*unsupported_cap));
            }
            assert!(
                authorize_command(
                    "tabs.open",
                    mixed,
                    mobile,
                    &json!({ "url": "https://example.com" })
                )
                .is_ok()
            );
            assert_eq!(
                authorize_command(
                    "net.fetch",
                    mixed,
                    mobile,
                    &json!({ "url": "https://example.com" })
                ),
                Err(CommandError::MissingCapabilities {
                    command: "net.fetch",
                    missing: PluginCapabilitySet::single(PluginCapability::Net),
                })
            );
            assert!(matches!(
                authorize_command("process.spawn", mixed, mobile, &json!({ "command": "ls" })),
                Err(CommandError::UnsupportedOnPlatform {
                    command: "process.spawn",
                    ..
                })
            ));
        }
    }
}
