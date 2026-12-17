use std::ops::Range;

use gpui::Context;

use super::{InputEvent, TextInput};

impl TextInput {
    pub fn accepting(mut self, accepts: fn(&str) -> bool) -> Self {
        self.options.accepts = Some(accepts);
        self
    }

    pub(super) fn refuses(&self, range: Range<usize>, insert: &str) -> bool {
        self.options.accepts.is_some_and(|accepts| {
            let mut next = self.text.clone();
            next.replace_range(range, insert);
            !accepts(&next) && (!insert.is_empty() || accepts(&self.text))
        })
    }

    pub(super) fn over_max_len(
        &mut self,
        replaced: usize,
        inserted: usize,
        deleting: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let refused = self.options.max_len.is_some_and(|max_len| {
            inserted > replaced && self.text.len() - replaced + inserted > max_len
        });
        self.refused_long = refused;
        if refused {
            cx.emit(InputEvent::Changed { deleting });
            cx.notify();
        }
        refused
    }
}
