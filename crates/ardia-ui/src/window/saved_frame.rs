use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::Frame;
use ardia_state::windows::BrowserWindow;
use ardia_state::{Action, WindowId};
use gpui::{App, Context, Task, Window, WindowBounds, WindowOptions};

use crate::host::UiHost;
use crate::window::browser_window::BrowserWindowView;

pub const APP_SAVES_FRAMES: bool = cfg!(target_os = "windows");
const SAVE_DELAY: Duration = Duration::from_millis(250);

pub fn restore(options: &mut WindowOptions, saved: &BrowserWindow, cx: &App) {
    let Some(WindowBounds::Windowed(bounds)) = options.window_bounds else {
        return;
    };
    if saved.frame.is_some() {
        options.display_id = cx
            .displays()
            .iter()
            .find(|display| display.bounds().contains(&bounds.center()))
            .map(|display| display.id());
    }
    if saved.maximized {
        options.window_bounds = Some(WindowBounds::Maximized(bounds));
    }
}

fn placement(bounds: WindowBounds) -> Option<(Frame, bool)> {
    let (bounds, maximized) = match bounds {
        WindowBounds::Windowed(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) => (bounds, true),
        WindowBounds::Fullscreen(_) => return None,
    };
    let frame = Frame::new(
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
    );
    Some((frame, maximized))
}

pub fn watch(
    host: Arc<dyn UiHost>,
    id: WindowId,
    window: &mut Window,
    cx: &mut Context<BrowserWindowView>,
) {
    let mut pending: Option<Task<()>> = None;
    cx.observe_window_bounds(window, move |_, window, cx| {
        let (host, id) = (Arc::clone(&host), id.clone());
        let save_later = cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = view.update_in(cx, |_, window, _| save(host.as_ref(), id, window));
        });
        drop(pending.replace(save_later));
    })
    .detach();
}

fn save(host: &dyn UiHost, window_id: WindowId, window: &Window) {
    if !window.is_visible() {
        return;
    }
    let Some((frame, maximized)) = placement(window.window_bounds()) else {
        return;
    };
    host.dispatch(Action::SetWindowFrame {
        window: window_id,
        frame: Some(frame),
        maximized,
        fitted: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::ProfileId;
    use ardia_state::windows::WindowKind;
    use gpui::{Bounds, TestAppContext, point, px, size};

    fn bounds() -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(40.), px(60.)), size(px(1100.), px(700.)))
    }

    #[test]
    fn a_maximized_window_saves_the_frame_it_restores_to() {
        let frame = Frame::new(40.0, 60.0, 1100.0, 700.0);
        assert_eq!(
            placement(WindowBounds::Maximized(bounds())),
            Some((frame, true))
        );
        assert_eq!(
            placement(WindowBounds::Windowed(bounds())),
            Some((frame, false))
        );
        assert_eq!(placement(WindowBounds::Fullscreen(bounds())), None);
    }

    #[gpui::test]
    fn a_window_saved_maximized_opens_maximized_on_its_display(cx: &mut TestAppContext) {
        let mut saved = BrowserWindow::new(
            WindowId::from("w"),
            WindowKind::Main,
            ProfileId::default_profile(),
            0,
        );
        saved.frame = placement(WindowBounds::Windowed(bounds())).map(|(frame, _)| frame);
        saved.maximized = true;
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds())),
            ..WindowOptions::default()
        };
        cx.update(|cx| {
            restore(&mut options, &saved, cx);
            assert_eq!(
                options.display_id,
                cx.primary_display().map(|display| display.id())
            );
        });
        assert_eq!(
            options.window_bounds,
            Some(WindowBounds::Maximized(bounds()))
        );
    }
}
