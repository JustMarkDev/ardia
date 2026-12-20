use ardia_browsing_core::capabilities::{
    COMMANDS, CapabilitySupport, PluginCapability, PluginCapabilitySet, authorize_command,
    support_for,
};
use ardia_browsing_core::features::Platform;

use crate::features::MobilePlatform;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileCapabilitySupport {
    Supported,
    Adapted { note: String },
    Unsupported { reason: String },
}

impl From<CapabilitySupport> for MobileCapabilitySupport {
    fn from(support: CapabilitySupport) -> Self {
        match support {
            CapabilitySupport::Supported => Self::Supported,
            CapabilitySupport::Adapted { note } => Self::Adapted {
                note: note.to_owned(),
            },
            CapabilitySupport::Unsupported { reason } => Self::Unsupported {
                reason: reason.to_owned(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePluginCapabilityInfo {
    pub key: String,
    pub title: String,
    pub blast_radius: String,
    pub support: MobileCapabilitySupport,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePluginCommandInfo {
    pub id: String,
    pub module: String,
    pub summary: String,
    pub required_capabilities: Vec<String>,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCommandCheck {
    pub allowed: bool,
    pub error: Option<String>,
}

#[uniffi::export]
#[must_use]
pub fn plugin_capabilities_for(platform: MobilePlatform) -> Vec<MobilePluginCapabilityInfo> {
    let target: Platform = platform.into();
    PluginCapability::ALL
        .into_iter()
        .map(|capability| MobilePluginCapabilityInfo {
            key: capability.key().to_owned(),
            title: capability.title().to_owned(),
            blast_radius: capability.blast_radius().as_str().to_owned(),
            support: support_for(capability, target).into(),
        })
        .collect()
}

#[uniffi::export]
#[must_use]
pub fn plugin_commands_for(platform: MobilePlatform) -> Vec<MobilePluginCommandInfo> {
    let target: Platform = platform.into();
    COMMANDS
        .iter()
        .map(|command| MobilePluginCommandInfo {
            id: command.id.to_owned(),
            module: command.module.as_str().to_owned(),
            summary: command.summary.to_owned(),
            required_capabilities: command
                .required_capabilities
                .iter()
                .map(|capability| capability.key().to_owned())
                .collect(),
            available: command.is_available_on(target),
        })
        .collect()
}

#[uniffi::export]
#[must_use]
pub fn check_plugin_command(
    command_id: String,
    granted_keys: Vec<String>,
    platform: MobilePlatform,
    params_json: String,
) -> MobileCommandCheck {
    let mut granted = PluginCapabilitySet::empty();
    for key in granted_keys {
        let Some(capability) = PluginCapability::from_key(&key) else {
            return MobileCommandCheck {
                allowed: false,
                error: Some(format!("unknown plugin capability: {key}")),
            };
        };
        granted.insert(capability);
    }

    let params: serde_json::Value = match serde_json::from_str(&params_json) {
        Ok(value) => value,
        Err(err) => {
            return MobileCommandCheck {
                allowed: false,
                error: Some(format!("invalid params JSON: {err}")),
            };
        }
    };

    match authorize_command(&command_id, granted, platform.into(), &params) {
        Ok(_) => MobileCommandCheck {
            allowed: true,
            error: None,
        },
        Err(err) => MobileCommandCheck {
            allowed: false,
            error: Some(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_capabilities_cover_all_manifest_v3_keys() {
        for platform in [MobilePlatform::Ios, MobilePlatform::Android] {
            let caps = plugin_capabilities_for(platform);
            assert_eq!(caps.len(), PluginCapability::ALL.len());
            assert!(caps.iter().any(|item| {
                item.key == "tabs" && item.support == MobileCapabilitySupport::Supported
            }));
            assert!(caps.iter().any(|item| {
                item.key == "chrome"
                    && matches!(item.support, MobileCapabilitySupport::Adapted { .. })
            }));
            assert!(caps.iter().any(|item| {
                item.key == "process"
                    && matches!(item.support, MobileCapabilitySupport::Unsupported { .. })
            }));
        }
    }

    #[test]
    fn mobile_commands_mark_desktop_only_unavailable() {
        for platform in [MobilePlatform::Ios, MobilePlatform::Android] {
            let commands = plugin_commands_for(platform);
            assert_eq!(commands.len(), COMMANDS.len());
            assert!(
                commands
                    .iter()
                    .any(|item| item.id == "tabs.open" && item.available)
            );
            assert!(
                commands
                    .iter()
                    .any(|item| item.id == "cdp.attach" && !item.available)
            );
            assert!(
                commands
                    .iter()
                    .any(|item| item.id == "tabs.layout" && !item.available)
            );
        }
    }

    #[test]
    fn check_plugin_command_enforces_grants_platform_and_params() {
        let allowed = check_plugin_command(
            "tabs.open".to_owned(),
            vec!["tabs".to_owned()],
            MobilePlatform::Ios,
            r#"{"url":"https://example.com"}"#.to_owned(),
        );
        assert!(allowed.allowed);
        assert!(allowed.error.is_none());

        let missing_grant = check_plugin_command(
            "tabs.open".to_owned(),
            Vec::new(),
            MobilePlatform::Android,
            r#"{"url":"https://example.com"}"#.to_owned(),
        );
        assert!(!missing_grant.allowed);
        assert!(missing_grant.error.is_some());

        let desktop_only = check_plugin_command(
            "process.spawn".to_owned(),
            vec!["process".to_owned()],
            MobilePlatform::Ios,
            r#"{"command":"ls"}"#.to_owned(),
        );
        assert!(!desktop_only.allowed);
        assert!(desktop_only.error.is_some());

        let bad_key = check_plugin_command(
            "tabs.list".to_owned(),
            vec!["notACapability".to_owned()],
            MobilePlatform::Android,
            "{}".to_owned(),
        );
        assert!(!bad_key.allowed);
        assert!(bad_key.error.is_some());

        let bad_json = check_plugin_command(
            "tabs.list".to_owned(),
            vec!["tabs".to_owned()],
            MobilePlatform::Ios,
            "{not-json".to_owned(),
        );
        assert!(!bad_json.allowed);
        assert!(bad_json.error.is_some());
    }

    #[test]
    fn every_mobile_command_checks_consistently_across_ios_and_android() {
        use ardia_browsing_core::capabilities::{FieldType, find_command};

        for platform in [MobilePlatform::Ios, MobilePlatform::Android] {
            for info in plugin_commands_for(platform) {
                let spec = find_command(&info.id).unwrap();
                let mut map = serde_json::Map::new();
                for param in spec.params {
                    let value = match param.field_type {
                        FieldType::String => serde_json::json!("v"),
                        FieldType::Integer => serde_json::json!(1),
                        FieldType::Boolean => serde_json::json!(true),
                        FieldType::StringArray => serde_json::json!(["x"]),
                        FieldType::Object => serde_json::json!({}),
                    };
                    map.insert(param.name.to_owned(), value);
                }
                let params_json = serde_json::Value::Object(map).to_string();
                let check = check_plugin_command(
                    info.id.clone(),
                    info.required_capabilities.clone(),
                    platform,
                    params_json,
                );
                assert_eq!(check.allowed, info.available, "{}", info.id);
                assert_eq!(check.error.is_none(), info.available, "{}", info.id);
            }

            let full_access_tabs = check_plugin_command(
                "tabs.open".to_owned(),
                vec!["fullAccess".to_owned()],
                platform,
                r#"{"url":"https://example.com"}"#.to_owned(),
            );
            assert!(!full_access_tabs.allowed);
            assert!(full_access_tabs.error.is_some());
        }
    }
}
