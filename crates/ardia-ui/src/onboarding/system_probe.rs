use gpui::{AppContext, Context};

use super::OnboardingWindowView;
use crate::host::OnboardingSystem;

impl OnboardingWindowView {
    pub(crate) fn system(&self) -> OnboardingSystem {
        self.probed_system.unwrap_or_default()
    }

    pub(super) fn probe_system(&self, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |view, cx| {
            let system = cx
                .background_spawn(async move { host.onboarding_system() })
                .await;
            view.update(cx, |view, cx| {
                view.probed_system = Some(system);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
