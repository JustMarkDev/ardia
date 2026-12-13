use super::{Chrome, CommandPanel, Variant, body};
use crate::chrome_slots::{self, SlotId};
use crate::primitives::text_input::TextInput;
use gpui::{AnyElement, App, Entity, Window, div, prelude::*};
use std::{cell::Cell, rc::Rc};

#[derive(IntoElement)]
struct InputFallback {
    mounted: Rc<Cell<bool>>,
    input: Entity<TextInput>,
}

impl RenderOnce for InputFallback {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .when(!self.mounted.get(), |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h_0()
                        .overflow_hidden()
                        .debug_selector(|| "command-input-fallback".into())
                        .child(self.input),
                )
            })
    }
}

pub(super) fn popup(
    c: &Chrome,
    variant: Variant,
    panel: &CommandPanel,
    width: f32,
    live: bool,
) -> AnyElement {
    let window = c.window.id.as_str();
    let custom = [SlotId::OmniboxInput, SlotId::OmniboxPopup]
        .into_iter()
        .any(|slot| chrome_slots::shown_in(slot, window));
    let guard = (custom && live).then(|| InputFallback {
        mounted: Rc::default(),
        input: panel.input.clone(),
    });
    let content = chrome_slots::compose(SlotId::OmniboxPopup, window, None, || {
        let input = chrome_slots::compose(SlotId::OmniboxInput, window, None, || {
            let input = panel.input.clone().into_any_element();
            match &guard {
                Some(guard) => chrome_slots::tracked(input, guard.mounted.clone()),
                None => input,
            }
        });
        body(c, variant, Some((panel, input)), width).into_any_element()
    });
    if guard.is_none()
        && (live || !(custom || chrome_slots::shown_in(SlotId::OmniboxResultRow, window)))
    {
        return content;
    }
    div()
        .relative()
        .child(content)
        .children(guard)
        .when(!live, |this| {
            this.child(div().absolute().inset_0().occlude())
        })
        .into_any_element()
}
