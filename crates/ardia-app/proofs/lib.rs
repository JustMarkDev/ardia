#![cfg(kani)]
#![allow(dead_code)]

extern crate self as ardia_ui;

mod app;
mod clock;

use clock::Instant;
use std::time::Duration;

#[path = "../src/hidden_windows/admission.rs"]
mod admission;
#[path = "../src/content_blocker/bridge_read.rs"]
mod bridge_read;
#[path = "../src/content_blocker/hold.rs"]
mod hold;
#[path = "../src/updater/desktop/lifecycle.rs"]
mod lifecycle;
#[path = "../src/onboarding_launch.rs"]
mod onboarding_launch;
#[path = "../src/reconcile/placement.rs"]
mod placement;
#[path = "../src/pointer/mod.rs"]
mod pointer;
#[path = "../src/telemetry_events/process_work/share.rs"]
mod share;
#[path = "../../ardia-ui/src/sidebar/snapshot_key.rs"]
mod snapshot_key;
#[path = "../src/extension_package/sources.rs"]
mod sources;
#[path = "../../ardia-ui/src/updater_types.rs"]
mod updater_types;

pub use app::{OnboardingRecord, host, keybindings};
pub(crate) use app::{desktop_update_worker, net, windows_updates};
pub(crate) use app::{link_clicks, mouse_gestures, mouse_shortcuts, peek_links};
