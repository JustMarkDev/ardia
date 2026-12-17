use std::rc::Rc;

use ardia_theme::RgbaColor;
use gpui::{
    App, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement, ParentElement, Render,
    RenderOnce, SharedString, Styled, Subscription, Window, div, prelude::*,
};

use crate::look::Palette;
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::tokens::space;
use crate::scale::px;

pub type ApplyHex = Rc<dyn Fn(RgbaColor, bool, &mut Window, &mut App)>;

pub const HEX_PLACEHOLDER: &str = "#RRGGBB";
pub const HEX_LABEL: &str = "Hex color";

pub const HEX_DIGITS: usize = 6;

pub fn hex_draft(text: &str) -> bool {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    digits.len() <= HEX_DIGITS && digits.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn typed_colour(text: &str) -> Option<RgbaColor> {
    RgbaColor::parse_hex_rgb(text)
}

pub fn live_colour(text: &str) -> Option<RgbaColor> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.len() == HEX_DIGITS {
        typed_colour(text)
    } else {
        None
    }
}

fn hex_style(p: &Palette) -> InputStyle {
    InputStyle {
        caret: p.text,
        font_size: crate::primitives::tokens::type_size::small(),
        ..InputStyle::palette(p)
    }
}

pub struct HexField {
    input: Entity<TextInput>,
    target: Option<SharedString>,
    shown: Option<String>,
    apply: Option<ApplyHex>,
    _subscriptions: Vec<Subscription>,
}

impl HexField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(HEX_PLACEHOLDER, cx)
                .labelled(HEX_LABEL)
                .accepting(hex_draft)
        });
        let focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(&input, window, Self::on_input),
            cx.on_blur(&focus, window, |this, window, cx| this.commit(window, cx)),
        ];
        Self {
            input,
            target: None,
            shown: None,
            apply: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    pub fn follow(
        &mut self,
        target: SharedString,
        color: RgbaColor,
        apply: ApplyHex,
        style: InputStyle,
        cx: &mut Context<Self>,
    ) {
        self.apply = Some(apply);
        self.input
            .update(cx, |input, cx| input.set_style(style, cx));
        let retargeted = self.target.as_ref() != Some(&target);
        if retargeted {
            self.target = Some(target);
        }
        let hex = color.to_hex_rgb();
        if !retargeted && self.shown.as_deref() == Some(hex.as_str()) {
            return;
        }
        self.shown = Some(hex.clone());
        let typed = typed_colour(self.input.read(cx).text()).map(RgbaColor::to_hex_rgb);
        if retargeted || typed.as_deref() != Some(hex.as_str()) {
            self.show(hex, cx);
        }
        if retargeted {
            self.input.update(cx, |input, _| input.clear_history());
        }
    }

    fn on_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { .. } => {
                if let Some(color) = live_colour(input.read(cx).text()) {
                    self.apply_colour(color, false, window, cx);
                }
            }
            InputEvent::Submit(_) => self.commit(window, cx),
            InputEvent::Cancel => self.revert(cx),
            _ => {}
        }
    }

    fn apply_colour(
        &mut self,
        color: RgbaColor,
        settle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hex = color.to_hex_rgb();
        if self.shown.as_deref() == Some(hex.as_str()) {
            return;
        }
        self.shown = Some(hex);
        if let Some(apply) = self.apply.clone() {
            apply(color.opaque(), settle, window, cx);
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match typed_colour(self.input.read(cx).text()) {
            Some(color) => {
                self.apply_colour(color, true, window, cx);
                self.show(color.to_hex_rgb(), cx);
            }
            None => self.revert(cx),
        }
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        if let Some(hex) = self.shown.clone() {
            self.show(hex, cx);
        }
    }

    fn show(&mut self, hex: String, cx: &mut Context<Self>) {
        if self.input.read(cx).text() != hex {
            self.input
                .update(cx, |input, cx| input.set_text(hex, false, cx));
        }
    }
}

impl Focusable for HexField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for HexField {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.input.clone()
    }
}

#[derive(IntoElement)]
pub struct HexEntry {
    pub id: SharedString,
    pub target: SharedString,
    pub color: RgbaColor,
    pub apply: ApplyHex,
    pub p: Palette,
    pub width: f32,
}

impl RenderOnce for HexEntry {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let field = window.use_keyed_state(ElementId::Name(self.id.clone()), cx, |window, cx| {
            HexField::new(window, cx)
        });
        let style = hex_style(&self.p);
        field.update(cx, |field, cx| {
            field.follow(self.target, self.color, self.apply, style, cx)
        });
        let p = self.p;
        let debug_id = self.id.clone();
        div()
            .w(px(self.width))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(space::M))
            .child(
                div()
                    .flex_none()
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("Hex")),
            )
            .child(
                crate::primitives::controls::field_box(&p)
                    .id(self.id)
                    .debug_selector(move || debug_id.to_string())
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .cursor_text()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(crate::look::mono_font())
                            .child(field),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    struct Host {
        field: Entity<HexField>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(120.)).child(self.field.clone())
        }
    }

    #[gpui::test]
    fn the_hex_field_takes_only_hex_digits_up_to_a_full_colour(cx: &mut TestAppContext) {
        let (host, cx) = cx.add_window_view(|window, cx| Host {
            field: cx.new(|cx| HexField::new(window, cx)),
        });
        let input = host.read_with(cx, |host, cx| host.field.read(cx).input().clone());
        cx.update(|window, cx| crate::primitives::text_input::focus_input(&input, window, cx));
        let typed = |text: &str, cx: &mut VisualTestContext| {
            for typed in text.chars() {
                cx.simulate_input(&typed.to_string());
            }
            cx.run_until_parked();
            input.read_with(cx, |input, _| input.text().to_owned())
        };
        assert_eq!(typed("#zz1a2bq3c4d5e6", cx), "#1a2b3c");
        input.update(cx, |input, cx| input.set_text("", false, cx));
        assert_eq!(typed("ZZ0f0f0f0f", cx), "0f0f0f");
    }

    #[test]
    fn only_six_digit_drafts_apply_while_typing() {
        assert_eq!(
            live_colour("#1a2b3c").map(RgbaColor::to_hex_rgb).as_deref(),
            Some("#1A2B3C")
        );
        assert_eq!(
            live_colour(" 1A2B3C ")
                .map(RgbaColor::to_hex_rgb)
                .as_deref(),
            Some("#1A2B3C")
        );
        for draft in ["#", "#1", "#1a2", "1a2", "#1a2b", "#1a2b3", "#1a2b3c4"] {
            assert_eq!(live_colour(draft), None, "{draft:?} is still a draft");
        }
        assert_eq!(
            typed_colour("#1a2").map(RgbaColor::to_hex_rgb).as_deref(),
            Some("#11AA22")
        );
    }
}
