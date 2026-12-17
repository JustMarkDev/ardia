use ardia_state::shortcuts::Platform;
use gpui::{App, MouseDownEvent, Window};

pub fn desktop_owns_titlebar_menu(
    platform: Platform,
    titled_by_desktop: bool,
    full_screen: bool,
    supports_menu: bool,
) -> bool {
    platform == Platform::Linux && supports_menu && !titled_by_desktop && !full_screen
}

fn available(window: &Window, cx: &App) -> bool {
    desktop_owns_titlebar_menu(
        crate::platform::current(cx),
        crate::window::caption_buttons::titled_by_desktop(window),
        window.is_fullscreen(),
        window.window_controls().window_menu,
    )
}

pub fn guard(button: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    use gpui::{InteractiveElement, MouseButton};
    button.on_mouse_down(MouseButton::Right, control_press)
}

pub fn control_press(_: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if available(window, cx) {
        cx.stop_propagation();
    }
}

pub fn show(event: &MouseDownEvent, window: &mut Window, cx: &mut App) -> bool {
    if window.default_prevented() || !available(window, cx) {
        return false;
    }
    cx.stop_propagation();
    window.show_window_menu(event.position);
    true
}

pub type ToolbarRight = std::rc::Rc<std::cell::Cell<gpui::Pixels>>;

pub fn measure_toolbar_right(right: ToolbarRight) -> impl gpui::IntoElement {
    use gpui::Styled;
    gpui::canvas(
        move |bounds, _, _| right.set(bounds.right()),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub fn toolbar(
    upper: bool,
    right: Option<ToolbarRight>,
    windows_strip: Option<crate::window::layout::Rect>,
) -> gpui::Div {
    use gpui::{InteractiveElement, MouseButton, div};
    let bar = div().on_mouse_down(MouseButton::Left, move |event, window, _| {
        if crate::window::caption_buttons::pointer_in_windows_strip(
            windows_strip,
            event.position,
            window,
        ) {
            return;
        }
        super::titlebar_press(event, window);
    });
    if !upper {
        return bar;
    }
    bar.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        if right
            .as_ref()
            .is_none_or(|edge| event.position.x < edge.get())
        {
            show(event, window, cx);
        }
    })
}
