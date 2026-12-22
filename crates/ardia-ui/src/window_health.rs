use std::time::Duration;

use ardia_profile::expect::{
    self, Handoff, Kind, PlatformFocus, PresentPath, Presenting, Renderer, StalledWith, Surface,
    Token,
};
use gpui::{AnyWindowHandle, App, Window};

const REFRESH_AHEAD_OF_DEADLINE: Duration = Duration::from_millis(50);

pub fn window_number(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

pub fn watch_frames(window: &Window) {
    window
        .on_frame_presented(|timing, window, _| {
            expect::frame_presented(window_number(window), timing.submitted_at);
        })
        .detach();
}

fn renderer(health: gpui::RendererHealth) -> Renderer {
    Renderer {
        presentation: health.presentation,
        path: PresentPath {
            gesture_mode: health.gesture_mode,
            pending_material_motion: health.pending_material_motion,
            presents_with_transaction: health.presents_with_transaction,
        },
        handoff: Handoff {
            uses_chrome_surfaces: health.uses_chrome_surfaces,
            chrome_surfaces_bound: health.chrome_surfaces_bound,
            observing_commit: health.observing_commit,
        },
        unpresented_frames: health.unpresented_frames,
        unavailable_drawables: health.unavailable_drawables,
        deferred_presents_pending: health.deferred_presents_pending,
        deferred_presents_presented: health.deferred_presents_presented,
        deferred_presents_superseded: health.deferred_presents_superseded,
        link_frames_deferred: health.link_frames_deferred,
        composited_frames: health.composited_frames,
        composited_live: health.composited_live,
        composited_placed: health.composited_placed,
    }
}

pub fn refresh(window: &Window) {
    let platform = window.presentation_health();
    let active = window.is_window_active();
    expect::update_health(window_number(window), |health| {
        health.platform = PlatformFocus {
            key: platform.key,
            main: platform.main,
            visible: platform.on_screen,
        };
        health.presenting = Presenting {
            display_link_attached: platform.display_link_attached,
            drawables_parked: platform.drawables_parked,
            pending_presents: platform.pending_presents,
            renderer: platform.renderer.map(renderer),
            stall_recoveries: platform
                .renderer
                .map_or(0, |renderer| renderer.stall_recoveries),
            stalled_with: StalledWith::from_bits(
                platform
                    .renderer
                    .map_or(0, |renderer| renderer.stalled_with.0),
            ),
        };
        health.focus.gpui_active = active;
    });
}

pub fn refresh_all(cx: &mut App) {
    for handle in cx.windows() {
        let _ = handle.update(cx, |_, window, _| refresh(window));
    }
}

pub fn expect_in(handle: AnyWindowHandle, kind: Kind, cx: &mut App) -> Option<Token> {
    let window = handle.window_id().as_u64();
    let category = expect::category_of(window)?;
    let token = expect::expect(kind, Surface { category, window })?;
    refresh_before_deadline(handle, kind, cx);
    Some(token)
}

pub fn refresh_before_deadline(handle: AnyWindowHandle, kind: Kind, cx: &mut App) {
    let lead = Duration::from_nanos(kind.deadline_ns()).saturating_sub(REFRESH_AHEAD_OF_DEADLINE);
    let timer = cx.background_executor().timer(lead);
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, _| refresh(window));
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stall_flag_names_match_gpuis() {
        assert_eq!(
            gpui::StallFlags::NAMES,
            ardia_profile::expect::STALL_FLAG_NAMES
        );
    }
    use ardia_profile::expect::Category;
    use gpui::{IntoElement, Render, TestAppContext, div};

    struct Plain;

    impl Render for Plain {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn a_private_window_without_profiling_fulfils_its_first_frame_from_presented_frames(
        cx: &mut TestAppContext,
    ) {
        let (_, cx) = cx.add_window_view(|window, _| {
            watch_frames(window);
            Plain
        });
        let handle = cx.update(|window, _| window.window_handle());
        let number = handle.window_id().as_u64();
        expect::window_opened(number, Category::Private);
        cx.update(|window, _| window.refresh());
        cx.simulate_display_frame(handle);
        cx.run_until_parked();
        let still_waiting = expect::cancel_window(Kind::WindowFirstFrame, number);
        expect::window_closed(number);
        assert_eq!(
            still_waiting, 0,
            "a presented frame fulfils window_first_frame"
        );
    }
}
