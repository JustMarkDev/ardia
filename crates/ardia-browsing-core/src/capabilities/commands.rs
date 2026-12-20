use std::fmt;

use serde_json::Value;

use crate::features::Platform;

pub use super::catalog::COMMANDS;
use super::matrix::{CapabilitySupport, effective_grants_for_platform, support_for};
use super::scopes::{
    PermissionScope, PluginCapability, PluginCapabilitySet, required_capabilities,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostModuleId {
    Tabs,
    Browser,
    State,
    Storage,
    Secrets,
    Clipboard,
    Net,
    Chrome,
    Cdp,
    Process,
    Fs,
    Engine,
}

impl HostModuleId {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tabs => "ardia/tabs",
            Self::Browser => "ardia/browser",
            Self::State => "ardia/state",
            Self::Storage => "ardia/storage",
            Self::Secrets => "ardia/secrets",
            Self::Clipboard => "ardia/clipboard",
            Self::Net => "ardia/net",
            Self::Chrome => "ardia/chrome",
            Self::Cdp => "ardia/cdp",
            Self::Process => "ardia/process",
            Self::Fs => "ardia/fs",
            Self::Engine => "ardia/engine",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    String,
    Integer,
    Boolean,
    StringArray,
    Object,
}

impl FieldType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::StringArray => "string[]",
            Self::Object => "object",
        }
    }

    #[must_use]
    pub fn matches(self, value: &Value) -> bool {
        match self {
            Self::String => value.is_string(),
            Self::Integer => value.is_i64() || value.is_u64(),
            Self::Boolean => value.is_boolean(),
            Self::StringArray => value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string)),
            Self::Object => value.is_object(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSpec {
    pub name: &'static str,
    pub field_type: FieldType,
    pub required: bool,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub module: HostModuleId,
    pub summary: &'static str,
    pub scope: PermissionScope,
    pub required_capabilities: &'static [PluginCapability],
    pub desktop_only: bool,
    pub params: &'static [ParamSpec],
}

impl CommandSpec {
    #[must_use]
    pub fn required_set(&self) -> PluginCapabilitySet {
        self.required_capabilities.iter().copied().collect()
    }

    #[must_use]
    pub fn is_available_on(&self, platform: Platform) -> bool {
        if self.desktop_only && platform.is_mobile() {
            return false;
        }
        self.required_capabilities
            .iter()
            .all(|&capability| support_for(capability, platform).is_available())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    UnknownCommand {
        command: String,
    },
    UnsupportedOnPlatform {
        command: &'static str,
        platform: Platform,
        reason: &'static str,
    },
    MissingCapabilities {
        command: &'static str,
        missing: PluginCapabilitySet,
    },
    InvalidParamsType {
        command: &'static str,
    },
    MissingParam {
        command: &'static str,
        param: &'static str,
    },
    UnknownParam {
        command: &'static str,
        param: String,
    },
    InvalidParamType {
        command: &'static str,
        param: &'static str,
        expected: FieldType,
    },
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCommand { command } => write!(f, "unknown plugin command: {command}"),
            Self::UnsupportedOnPlatform {
                command,
                platform,
                reason,
            } => write!(
                f,
                "command {command} is unsupported on {platform:?}: {reason}"
            ),
            Self::MissingCapabilities { command, missing } => {
                let keys: Vec<&str> = missing.iter().map(PluginCapability::key).collect();
                write!(
                    f,
                    "command {command} requires missing capabilities: {}",
                    keys.join(", ")
                )
            }
            Self::InvalidParamsType { command } => {
                write!(f, "command {command} params must be a JSON object")
            }
            Self::MissingParam { command, param } => {
                write!(f, "command {command} is missing required param: {param}")
            }
            Self::UnknownParam { command, param } => {
                write!(f, "command {command} received unknown param: {param}")
            }
            Self::InvalidParamType {
                command,
                param,
                expected,
            } => write!(
                f,
                "command {command} param {param} must have type {}",
                expected.as_str()
            ),
        }
    }
}

impl std::error::Error for CommandError {}

pub fn validate_command_catalog() -> Result<(), &'static str> {
    for (index, command) in COMMANDS.iter().enumerate() {
        if command.id.is_empty() {
            return Err("command id must not be empty");
        }
        if command.summary.is_empty() {
            return Err("command summary must not be empty");
        }
        if command.required_capabilities.is_empty() {
            return Err("command must declare at least one required capability");
        }
        if !command
            .required_set()
            .contains_all(required_capabilities(command.scope))
        {
            return Err("command required_capabilities must cover its permission scope");
        }
        if !command.desktop_only {
            for platform in [Platform::Ios, Platform::Android] {
                if !command.is_available_on(platform) {
                    return Err("portable command must only require mobile-available capabilities");
                }
            }
        }
        for other in COMMANDS.iter().skip(index + 1) {
            if other.id == command.id {
                return Err("duplicate command id");
            }
        }
        for (param_index, param) in command.params.iter().enumerate() {
            if param.name.is_empty() {
                return Err("command param name must not be empty");
            }
            if param.description.is_empty() {
                return Err("command param description must not be empty");
            }
            for other_param in command.params.iter().skip(param_index + 1) {
                if other_param.name == param.name {
                    return Err("duplicate command param name");
                }
            }
        }
    }
    Ok(())
}

#[must_use]
pub fn commands_for_platform(platform: Platform) -> Vec<&'static CommandSpec> {
    COMMANDS
        .iter()
        .filter(|command| command.is_available_on(platform))
        .collect()
}

#[must_use]
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|command| command.id == id)
}

pub fn validate_params(spec: &CommandSpec, params: &Value) -> Result<(), CommandError> {
    let Some(map) = params.as_object() else {
        return Err(CommandError::InvalidParamsType { command: spec.id });
    };

    for key in map.keys() {
        if !spec.params.iter().any(|param| param.name == key) {
            return Err(CommandError::UnknownParam {
                command: spec.id,
                param: key.clone(),
            });
        }
    }

    for param in spec.params {
        match map.get(param.name) {
            None | Some(Value::Null) if !param.required => {}
            None | Some(Value::Null) => {
                return Err(CommandError::MissingParam {
                    command: spec.id,
                    param: param.name,
                });
            }
            Some(value) => {
                if !param.field_type.matches(value) {
                    return Err(CommandError::InvalidParamType {
                        command: spec.id,
                        param: param.name,
                        expected: param.field_type,
                    });
                }
            }
        }
    }

    Ok(())
}

pub fn authorize_command(
    command_id: &str,
    granted: PluginCapabilitySet,
    platform: Platform,
    params: &Value,
) -> Result<&'static CommandSpec, CommandError> {
    let Some(spec) = find_command(command_id) else {
        return Err(CommandError::UnknownCommand {
            command: command_id.to_owned(),
        });
    };

    for &capability in spec.required_capabilities {
        if let CapabilitySupport::Unsupported { reason } = support_for(capability, platform) {
            return Err(CommandError::UnsupportedOnPlatform {
                command: spec.id,
                platform,
                reason,
            });
        }
    }

    if spec.desktop_only && platform.is_mobile() {
        return Err(CommandError::UnsupportedOnPlatform {
            command: spec.id,
            platform,
            reason: "Command is restricted to desktop platforms",
        });
    }

    let effective = effective_grants_for_platform(granted, platform);
    let missing = spec.required_set().difference(effective);
    if !missing.is_empty() {
        return Err(CommandError::MissingCapabilities {
            command: spec.id,
            missing,
        });
    }

    validate_params(spec, params)?;
    Ok(spec)
}
