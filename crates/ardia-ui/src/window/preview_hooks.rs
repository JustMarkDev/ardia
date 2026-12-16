use gpui::{AnyElement, App};

#[cfg(feature = "preview")]
pub struct PreviewPill(pub gpui::Entity<crate::report::pill::RecordingPillView>);
#[cfg(feature = "preview")]
impl gpui::Global for PreviewPill {}

#[cfg(feature = "preview")]
pub struct PreviewAlert;
#[cfg(feature = "preview")]
impl gpui::Global for PreviewAlert {}

#[cfg(feature = "preview")]
impl super::browser_window::BrowserWindowView {
    pub fn preview_message(
        &mut self,
        msg: crate::msg::Msg,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle(msg, window, cx);
        cx.notify();
    }
}

pub(crate) fn alert_active(cx: &App) -> bool {
    #[cfg(feature = "preview")]
    {
        cx.has_global::<PreviewAlert>()
    }
    #[cfg(not(feature = "preview"))]
    {
        let _ = cx;
        false
    }
}

pub(crate) fn pill_overlay(cx: &App) -> Option<AnyElement> {
    #[cfg(feature = "preview")]
    {
        use gpui::{IntoElement, ParentElement, Styled, div};
        cx.try_global::<PreviewPill>().map(|pill| {
            div()
                .absolute()
                .top(gpui::px(54.))
                .w_full()
                .h(gpui::px(40.))
                .child(pill.0.clone())
                .into_any_element()
        })
    }
    #[cfg(not(feature = "preview"))]
    {
        let _ = cx;
        None
    }
}
