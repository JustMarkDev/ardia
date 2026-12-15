use ardia_state::TabId;
use ardia_ui::media::session::MediaAction;
use ardia_ui::media::speed::{shown_rate, stepped};

use crate::coordinator::AppCoordinator;
use crate::menu_bridge::CommandOutcome;

impl AppCoordinator {
    pub(crate) fn step_speed(
        &self,
        tab: Option<TabId>,
        step: Option<&str>,
    ) -> Result<CommandOutcome, String> {
        let (tab, step) = tab
            .zip(step)
            .ok_or("playbackSpeed needs faster, slower or normal")?;
        let rate = self
            .media_session_of(&tab)
            .as_ref()
            .and_then(shown_rate)
            .ok_or_else(|| format!("tab {} has no media to change the speed of", tab.as_str()))?;
        if let Some(rate) = stepped(rate, step) {
            self.run_media_action(tab, MediaAction::SetRate(rate));
        }
        Ok(CommandOutcome::Ran)
    }
}
