use super::*;
use crate::chrome_slots::{self, SlotId};

pub(super) fn questions(step: Step, stock: AnyElement) -> AnyElement {
    if !matches!(step, Step::Layout | Step::Tabs | Step::Look | Step::Pins)
        || !chrome_slots::shown_in(SlotId::OnboardingRoot, "onboarding")
    {
        return stock;
    }
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(chrome_slots::compose(
            SlotId::OnboardingRoot,
            "onboarding",
            None,
            || stock,
        ))
        .into_any_element()
}

impl OnboardingWindowView {
    pub(super) fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let ink = self.ink();
        let cancel = self.listen(cx, |this, window, cx| this.cancel(window, cx));
        div()
            .h(px(TITLE_BAR))
            .flex_none()
            .px(px(COLUMN_PAD))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                crate::sidebar::header::move_window_natively(window)
            })
            .when(self.flow.redo, |this| {
                this.child(
                    div()
                        .id("onboarding-cancel")
                        .cursor_pointer()
                        .text_size(px(crate::primitives::tokens::type_size::body()))
                        .text_color(ink.subtitle)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cancel)
                        .child(crate::i18n::t("Cancel")),
                )
            })
            .into_any_element()
    }
}
