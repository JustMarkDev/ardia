use ardia_state::windows::Popover;
use ardia_theme::tokens::opacity::TINT_BLEND;
use gpui::{AnyElement, MouseButton, ParentElement, div, prelude::*};

use super::{DOWNLOADS_GLYPH, DOWNLOADS_SIZE, toggle_downloads_panel};
use crate::content::find_bar::with_shortcut;
use crate::keybindings::hint;
use crate::msg::{MenuTarget, Msg};
use crate::popovers::{downloads::ButtonSpot, drawn_anchor};
use crate::primitives::controls::{progress_ring, tooltip};
use crate::primitives::icons::{Icon, icon};
use crate::window::chrome::Chrome;
use crate::window::place_at::PlaceAt;

pub fn downloads_button(c: &Chrome, spot: ButtonSpot) -> AnyElement {
    let p = *c.p;
    let progress = c.state.downloads.active_progress();
    let open = c.window.chrome.downloads_open
        || matches!(c.window.chrome.popover, Some(Popover::Downloads));
    let tip = with_shortcut("Downloads", hint(c.state, "downloads"));
    crate::primitives::controls::IconButton::toolbar_surface(
        "downloads-button",
        "Downloads",
        DOWNLOADS_SIZE,
        ardia_theme::tokens::radius::toolbar(),
        open,
        &p,
    )
    .debug_selector(|| "downloads-button".into())
    .observe_control_click(crate::press_telemetry::dead_click::DOWNLOADS)
    .on_mouse_down(MouseButton::Left, {
        let window_id = c.window.id.clone();
        move |event, _, cx| {
            crate::popovers::downloads::note_button_press(&window_id, event);
            cx.stop_propagation();
        }
    })
    .on_click({
        let emit = c.emit.clone();
        let window_id = c.window.id.clone();
        move |event, window, cx| {
            let pressed = matches!(event, gpui::ClickEvent::Mouse(_));
            toggle_downloads_panel(&emit, &window_id, open, pressed, window, cx);
        }
    })
    .on_mouse_down(MouseButton::Right, {
        let emit = c.emit.clone();
        move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::Menu(Some((MenuTarget::DownloadsButton, event.position))),
                window,
                cx,
            );
        }
    })
    .when(
        !open && !matches!(c.ui.menu, Some((MenuTarget::DownloadsButton, _))),
        |this| this.tooltip(tooltip(tip, c.p)),
    )
    .when_some(
        crate::pages::downloads::newest_draggable_download(c.state, &c.window.id),
        |this, newest| {
            crate::primitives::file_drag::drags_file_privately(
                this,
                &newest.path,
                newest.file,
                c.host
                    .file_icon(&newest.path, crate::primitives::file_drag::FILE_DRAG_ICON),
            )
        },
    )
    .on_drop({
        let emit = c.emit.clone();
        let window_id = c.window.id.clone();
        move |_: &crate::primitives::file_drag::PrivateFileDrag, window, cx| {
            toggle_downloads_panel(&emit, &window_id, open, true, window, cx);
        }
    })
    .child(drawn_anchor::probe(&c.window.id, spot.anchor(), open))
    .child(icon(
        Icon::ArrowDownCircle,
        DOWNLOADS_GLYPH,
        p.downloads_tint,
    ))
    .when_some(progress, |this, fraction| {
        let track = p.downloads_tint.opacity(TINT_BLEND);
        let ring = progress_ring(19., fraction as f32, track, p.form_accent);
        this.child(div().centred_overlay().child(ring))
    })
    .into_any_element()
}
