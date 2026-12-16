use super::*;
impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "icon");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for PillButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "pill");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for StepperButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "stepper");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for CloseButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "close");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for PushButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "push");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
