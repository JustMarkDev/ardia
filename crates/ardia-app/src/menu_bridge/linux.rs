use ardia_state::TabId;
use ardia_state::commands::Command;

use crate::coordinator::AppCoordinator;

pub(crate) fn share_url(_: &AppCoordinator, _: &TabId, _: &str) -> Result<(), String> {
    Err(Command::Share
        .refusal()
        .unwrap_or("there's no share dialog")
        .to_owned())
}
