use super::{PointerDrag, Step, TextInput, px};
use gpui::{Context, Pixels, Point};

impl TextInput {
    pub(super) fn select_dragged_to(
        &mut self,
        mut position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut clipped = false;
        if let Some(bounds) = self.viewport.bounds {
            position.x = position.x.clamp(bounds.left(), bounds.right());
            if self.wraps() {
                let bottom = (bounds.bottom() - px(1.)).max(bounds.top());
                let y = position.y.clamp(bounds.top(), bottom);
                clipped = y != position.y;
                position.y = y;
            }
        }
        let revealing = self.viewport.reveal_caret;
        if let PointerDrag::Selecting {
            word_anchor: Some(anchor),
            ..
        } = &self.pointer.drag
        {
            let word = self.word_around(self.character_at(position));
            let range = anchor.start.min(word.start)..anchor.end.max(word.end);
            let reversed = word.start < anchor.start;
            if self.selection != range || self.reversed != reversed {
                self.select_range(range, cx);
                self.reversed = reversed;
                self.granularity = Step::Word;
            }
        } else {
            let index = self.index_for_position(position);
            if index != self.cursor() {
                self.select_to(index, cx);
            }
        }
        if clipped {
            self.viewport.reveal_caret = revealing;
        }
    }
}
