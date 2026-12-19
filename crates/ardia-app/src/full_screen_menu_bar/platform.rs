#[cfg(test)]
#[path = "visibility.rs"]
mod visibility;

pub(crate) fn watch(_on_change: impl Fn() + 'static) {}

pub fn shown_over(_window: &gpui::Window) -> bool {
    false
}
