use gpui::{App, Window};

use crate::coordinator::AppCoordinator;

pub(crate) fn follow_window_looks(coordinator: &AppCoordinator, cx: &mut App) {
    if !coordinator.presents_extension_windows() {
        return;
    }
    let handles = coordinator.bridge.lock().gpui.clone();
    for (window, look) in coordinator.take_wanted_looks(handles.keys()) {
        if let Some(handle) = handles.get(&window) {
            let _ = handle.update(cx, |_, gpui_window, _| {
                apply_extension_look(gpui_window, look);
            });
        }
    }
    let looks = handles
        .into_iter()
        .filter_map(|(window, handle)| {
            handle
                .update(cx, |_, gpui_window, _| {
                    let look = if gpui_window.is_fullscreen() {
                        ardia_engine::commands::ExtensionWindowState::Fullscreen
                    } else if gpui_window.is_maximized() {
                        ardia_engine::commands::ExtensionWindowState::Maximized
                    } else {
                        ardia_engine::commands::ExtensionWindowState::Normal
                    };
                    (window, look)
                })
                .ok()
        })
        .collect();
    coordinator.follow_window_looks(looks);
}

fn apply_extension_look(window: &mut Window, look: ardia_engine::commands::ExtensionWindowState) {
    use ardia_engine::commands::ExtensionWindowState as Look;
    match look {
        Look::Minimized => window.minimize_window(),
        Look::Fullscreen => {
            if !window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        }
        Look::Maximized => {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            if !window.is_maximized() {
                window.zoom_window();
            }
        }
        Look::Normal => {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            } else if window.is_maximized() {
                window.zoom_window();
            }
        }
    }
}
