use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::Frame;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{Action, BrowserState, WindowId};
use gpui::{App, Context, Task, Window, WindowBounds, WindowOptions};

use crate::host::UiHost;
use crate::window::browser_window::BrowserWindowView;

pub const APP_SAVES_FRAMES: bool = ardia_state::platform::PlatformProfile::current()
    .capabilities
    .app_saves_frames();
const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

type Unsaved = (Arc<dyn UiHost>, (Frame, bool));

crate::window::forget::window_state! {
    static UNSAVED: HashMap<WindowId, Unsaved>;
}

pub fn place_like_last(
    host: &Arc<dyn UiHost>,
    state: &BrowserState,
    window: &mut Arc<BrowserWindow>,
) {
    let only_main = window.kind == WindowKind::Main
        && state
            .windows
            .values()
            .all(|other| other.id == window.id || other.kind != WindowKind::Main);
    if !only_main || window.frame.is_some() {
        return;
    }
    let Some(last) = state.last_window_placement() else {
        return;
    };
    let window = Arc::make_mut(window);
    window.frame = Some(last.frame);
    window.maximized = last.maximized;
    note(host, &window.id, (last.frame, last.maximized));
}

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
    let mut timer: Option<Task<()>> = None;
    let mut last = placement(window.window_bounds());
    cx.observe_window_bounds(window, move |_, window, cx| {
        if !window.is_visible() {
            return;
        }
        let Some(placed) = placement(window.window_bounds()) else {
            return;
        };
        if last.replace(placed) == Some(placed) {
            return;
        }
        note(&host, &id, placed);
        let id = id.clone();
        let save_later = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_DEBOUNCE).await;
            flush(&id);
        });
        drop(timer.replace(save_later));
    })
    .detach();
}

fn note(host: &Arc<dyn UiHost>, id: &WindowId, placed: (Frame, bool)) {
    UNSAVED.with(|unsaved| {
        unsaved
            .borrow_mut()
            .insert(id.clone(), (Arc::clone(host), placed));
    });
}

pub fn flush(id: &WindowId) -> bool {
    let Some((host, (frame, maximized))) = UNSAVED.with(|unsaved| unsaved.borrow_mut().remove(id))
    else {
        return false;
    };
    host.dispatch(Action::SetWindowFrame {
        window: id.clone(),
        frame: Some(frame),
        maximized,
        fitted: false,
    });
    true
}

pub fn flush_all() {
    let ids: Vec<WindowId> = UNSAVED.with(|unsaved| unsaved.borrow().keys().cloned().collect());
    for id in ids {
        flush(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::ProfileId;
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

    #[gpui::test]
    fn a_window_closed_before_the_delay_still_saves_its_frame(cx: &mut TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        let host: Arc<dyn UiHost> = browser.host.clone();
        let frame = Frame::new(40.0, 60.0, 1100.0, 700.0);
        note(&host, &browser.window, (frame, true));
        assert!(flush(&browser.window));
        let state = browser.state();
        let saved = state.window(browser.window.as_str()).expect("open");
        assert_eq!((saved.frame, saved.maximized), (Some(frame), true));
        assert!(!flush(&browser.window));
    }

    #[gpui::test]
    fn a_fresh_window_opens_like_the_last_one_that_closed(cx: &mut TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        let host: Arc<dyn UiHost> = browser.host.clone();
        let frame = Frame::new(40.0, 60.0, 1100.0, 700.0);
        note(&host, &browser.window, (frame, true));
        assert!(flush(&browser.window));
        host.dispatch(Action::CloseWindow {
            window: browser.window,
        });
        let open = || {
            host.dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            });
            let state = host.store().snapshot();
            let id = state.window_order.last().expect("open").clone();
            let mut window = Arc::clone(state.window(id.as_str()).expect("open"));
            place_like_last(&host, &state, &mut window);
            window
        };
        let fresh = open();
        assert_eq!((fresh.frame, fresh.maximized), (Some(frame), true));
        assert!(flush(&fresh.id));
        let state = host.store().snapshot();
        let saved = state.window(fresh.id.as_str()).expect("open");
        assert_eq!((saved.frame, saved.maximized), (Some(frame), true));
        let second = open();
        assert_eq!((second.frame, second.maximized), (None, false));
    }
}
