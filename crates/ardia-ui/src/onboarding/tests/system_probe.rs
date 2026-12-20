use gpui::TestAppContext;

use crate::host::OnboardingSystemChoice;
use crate::mock::{HostCall, MockUiHost};
use crate::onboarding::OnboardingWindowView;

fn dock_choices(host: &MockUiHost) -> Vec<bool> {
    host.take_calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::OnboardingSystem(OnboardingSystemChoice { dock, .. }) => Some(dock),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn continuing_before_the_system_probe_lands_keeps_the_dock_choice(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let opened = host.clone();
    let handle = cx.add_window(|window, cx| {
        let mut view = OnboardingWindowView::open(opened, true, window, cx);
        assert!(view.probed_system.is_none());
        view.apply_system();
        view
    });
    assert_eq!(
        dock_choices(&host),
        vec![true],
        "the worker probes again and decides whether the Dock can take Ardia"
    );
    cx.run_until_parked();
    handle
        .update(cx, |view, _, _| {
            assert!(view.probed_system.is_some());
            view.apply_system();
        })
        .unwrap();
    assert_eq!(
        dock_choices(&host),
        vec![false],
        "a probe that found no Dock still leaves the Dock alone"
    );
}
