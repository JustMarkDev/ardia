use crate::window::layout::Rect;

pub trait PlaceAt: gpui::Styled + Sized {
    fn place_at(self, rect: Rect) -> Self {
        self.absolute()
            .left(crate::scale::px(rect.x))
            .top(crate::scale::px(rect.y))
            .w(crate::scale::px(rect.w))
            .h(crate::scale::px(rect.h))
    }

    fn centred_overlay(self) -> Self {
        self.absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
    }
}

impl<T: gpui::Styled> PlaceAt for T {}
