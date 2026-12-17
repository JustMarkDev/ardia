use ardia_state::Action;
use ardia_state::model::TabLayout;

use super::OnboardingWindowView;

const TAB_LAYOUT: &str = "tabLayout";

impl OnboardingWindowView {
    pub(super) fn apply_window_layout(&mut self, layout: TabLayout) {
        let owner = match self.layout_window.take() {
            Some(owner) => Some(owner),
            None => self.target.clone().inspect(|window| {
                let before = self.state.tab_layout(window.as_str());
                if let Some(saved) = self.flow.baseline.get_mut(TAB_LAYOUT) {
                    *saved = serde_json::to_value(before).unwrap_or_default();
                }
            }),
        };
        if let Some(window) = &owner
            && self.state.windows.contains_key(window)
        {
            self.host.dispatch(Action::SetTabLayout {
                window: Some(window.clone()),
                layout,
            });
        }
        self.layout_window = owner;
        self.release_settled_layout_owner();
    }

    pub(super) fn release_settled_layout_owner(&mut self) {
        if !self.flow.baseline.contains_key(TAB_LAYOUT) {
            self.layout_window = None;
        }
    }
}
