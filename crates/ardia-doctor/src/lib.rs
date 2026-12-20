#![forbid(unsafe_code)]

use ardia_units::{ScaleFactor, TextScaleFactor};
use serde::Serialize;
use std::{env::consts, io, time::Duration};

mod control;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub cli_control: bool,
    pub cli_private_windows: bool,
    pub memory_saver: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionBridge {
    Disabled,
    Ready,
    Disconnected,
    TimedOut,
    Unknown,
}

impl ExtensionBridge {
    pub fn scrub(status: &[u8]) -> Self {
        match status {
            b"disabled" => Self::Disabled,
            b"ready" => Self::Ready,
            b"disconnected" => Self::Disconnected,
            b"timedOut" => Self::TimedOut,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    schema_version: u8,
    os: &'static str,
    arch: &'static str,
    display_scale: f32,
    text_scale: f32,
    config: Config,
    control_socket: control::Status,
    extension_bridge: ExtensionBridge,
}

impl Snapshot {
    pub fn collect(
        config: Config,
        display: ScaleFactor,
        text: TextScaleFactor,
        bridge_status: &[u8],
        exchange: impl FnOnce(&[u8], Duration, &mut [u8]) -> io::Result<usize>,
    ) -> Self {
        Self {
            schema_version: 1,
            os: consts::OS,
            arch: consts::ARCH,
            display_scale: display.get(),
            text_scale: text.get(),
            config,
            control_socket: if config.cli_control {
                control::probe(exchange)
            } else {
                control::Status::Disabled
            },
            extension_bridge: ExtensionBridge::scrub(bridge_status),
        }
    }

    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod tests;
