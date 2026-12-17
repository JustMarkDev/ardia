use crate::{Context, IntoElement, Render, RequestFrameOptions, TestAppContext, Window, div};

struct EmptyView;

impl Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[crate::test]
fn idle_frame_requests_skip_the_power_state(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| EmptyView);
    let platform_window = cx.test_window(window.into());
    platform_window.simulate_frame_request(RequestFrameOptions::default());
    let thermal_queries = cx.test_platform.fast_thermal_state_queries.get();
    let power_queries = platform_window.films_while_hidden_queries();
    for _ in 0..10 {
        platform_window.simulate_frame_request(RequestFrameOptions::default());
    }
    assert_eq!(
        cx.test_platform.fast_thermal_state_queries.get(),
        thermal_queries
    );
    assert_eq!(platform_window.films_while_hidden_queries(), power_queries);

    window.update(cx, |_, window, _| window.refresh()).unwrap();
    platform_window.simulate_frame_request(RequestFrameOptions::default());
    assert_eq!(
        cx.test_platform.fast_thermal_state_queries.get(),
        thermal_queries
    );
    assert_eq!(
        platform_window.films_while_hidden_queries(),
        power_queries + 1
    );
}
