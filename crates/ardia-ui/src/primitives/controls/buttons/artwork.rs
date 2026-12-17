use super::*;
use crate::primitives::hover_fill::pressed_scale;
use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::{media, opacity};
use gpui::{ImageSource, ObjectFit, StyledImage, img};

pub const ARTWORK_PRESS_GROUP: &str = "artwork-press";
pub const ARTWORK_SCRIM: ardia_theme::RgbaColor = media::BACKDROP.with_alpha(opacity::HALF);

#[derive(IntoElement)]
pub struct ArtworkTile {
    id: ElementId,
    side: f32,
    corner: f32,
    fill: Hsla,
    image: Option<(ImageSource, f32)>,
    fallback: Option<(AnyElement, f32)>,
    pressed_by: Option<SharedString>,
    overlay: Vec<AnyElement>,
}

impl ArtworkTile {
    pub fn new(id: impl Into<ElementId>, side: f32, corner: f32, p: &Palette) -> Self {
        ArtworkTile {
            id: id.into(),
            side,
            corner,
            fill: p.control,
            image: None,
            fallback: None,
            pressed_by: None,
            overlay: Vec::new(),
        }
    }

    pub fn image(mut self, source: impl Into<ImageSource>) -> Self {
        self.image = Some((source.into(), 1.0));
        self
    }

    pub fn image_opacity(mut self, value: f32) -> Self {
        if let Some((_, shown)) = self.image.as_mut() {
            *shown = value;
        }
        self
    }

    pub fn fallback(mut self, glyph: impl IntoElement) -> Self {
        self.fallback = Some((glyph.into_any_element(), 1.0));
        self
    }

    pub fn dim_fallback(mut self) -> Self {
        if let Some((_, shown)) = self.fallback.as_mut() {
            *shown = opacity::HALF;
        }
        self
    }

    pub fn pressed_with(mut self, group: impl Into<SharedString>) -> Self {
        self.pressed_by = Some(group.into());
        self
    }

    pub fn pressed_with_button(self) -> Self {
        self.pressed_with(ARTWORK_PRESS_GROUP)
    }

    pub fn overlay(mut self, layer: impl IntoElement) -> Self {
        self.overlay.push(layer.into_any_element());
        self
    }
}

impl RenderOnce for ArtworkTile {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (side, corner) = (self.side, self.corner);
        div()
            .id(self.id)
            .flex_none()
            .relative()
            .size(px(side))
            .rounded(px(corner))
            .overflow_hidden()
            .bg(self.fill)
            .flex()
            .items_center()
            .justify_center()
            .when_some(self.pressed_by, |this, group| {
                this.group_active(group, |s| pressed_scale(s, CONTROL_PRESS_SCALE))
            })
            .map(|this| match (self.image, self.fallback) {
                (Some((source, shown)), _) => this.child(
                    img(source)
                        .absolute()
                        .left_0()
                        .top_0()
                        .size(px(side))
                        .rounded(px(corner))
                        .object_fit(ObjectFit::Cover)
                        .opacity(shown),
                ),
                (None, Some((glyph, shown))) => this.child(div().opacity(shown).child(glyph)),
                (None, None) => this,
            })
            .children(self.overlay)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArtworkFrame {
    Disc,
    Plate,
    Tile,
}

#[derive(IntoElement)]
pub struct ArtworkButton {
    id: ElementId,
    label: SharedString,
    frame: ArtworkFrame,
    side: f32,
    corner: f32,
    backing: Option<AnyElement>,
    reveal: Option<AnyElement>,
    content: Vec<AnyElement>,
    enabled: bool,
    tip: Option<SharedString>,
    selector: Option<SharedString>,
    keyboard: Option<gpui::FocusHandle>,
    p: Palette,
    on_click: Option<ClickHandler>,
}

impl ArtworkButton {
    fn with_frame(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        frame: ArtworkFrame,
        side: f32,
        corner: f32,
        p: &Palette,
    ) -> Self {
        ArtworkButton {
            id: id.into(),
            label: crate::i18n::shared(label.into()),
            frame,
            side,
            corner,
            backing: None,
            reveal: None,
            content: Vec::new(),
            enabled: true,
            tip: None,
            selector: None,
            keyboard: None,
            p: *p,
            on_click: None,
        }
    }

    pub fn disc(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        side: f32,
        p: &Palette,
    ) -> Self {
        Self::with_frame(id, label, ArtworkFrame::Disc, side, side / 2.0, p)
    }

    pub fn plate(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        corner: f32,
        p: &Palette,
    ) -> Self {
        Self::with_frame(id, label, ArtworkFrame::Plate, 0.0, corner, p)
    }

    pub fn tile(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        side: f32,
        corner: f32,
        p: &Palette,
    ) -> Self {
        Self::with_frame(id, label, ArtworkFrame::Tile, side, corner, p)
    }

    pub fn corner(&self) -> f32 {
        self.corner
    }

    pub fn backing(mut self, layer: impl IntoElement) -> Self {
        self.backing = Some(layer.into_any_element());
        self
    }

    pub fn reveal(mut self, glyph: impl IntoElement) -> Self {
        self.reveal = Some(glyph.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.content.push(child.into_any_element());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
        self
    }

    pub fn selector(mut self, name: impl Into<SharedString>) -> Self {
        self.selector = Some(name.into());
        self
    }

    pub fn keyboard(mut self, focus: gpui::FocusHandle) -> Self {
        self.keyboard = Some(focus);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    fn hover_layer(&self) -> Div {
        let group = SharedString::from(ARTWORK_PRESS_GROUP);
        let layer = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(px(self.corner))
            .opacity(0.0)
            .group_hover(group, |s| s.opacity(1.0));
        match self.frame {
            ArtworkFrame::Tile => layer
                .bg(hsla(ARTWORK_SCRIM))
                .flex()
                .items_center()
                .justify_center(),
            ArtworkFrame::Disc | ArtworkFrame::Plate => layer.bg(self.p.toolbar_hover),
        }
    }
}

impl RenderOnce for ArtworkButton {
    fn render(mut self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let enabled = self.enabled && self.on_click.is_some();
        let base = if enabled {
            clicks(
                div().id(self.id.clone()),
                self.on_click.take(),
                Some(self.label.clone()),
            )
        } else {
            div()
                .id(self.id.clone())
                .a11y_button(self.label.clone())
                .aria_disabled(true)
        };
        let focused = self
            .keyboard
            .as_ref()
            .is_some_and(|focus| enabled && focus.is_focused(window));
        let (frame, side, corner, p) = (self.frame, self.side, self.corner, self.p);
        let scrim = frame == ArtworkFrame::Tile;
        let wash = (!scrim).then(|| self.hover_layer());
        let reveal = self.reveal.take();
        let scrim = scrim.then(|| self.hover_layer().children(reveal));
        base.when_some(self.selector.take(), |this, name| {
            this.debug_selector(move || name.to_string())
        })
        .when_some(self.keyboard.take(), |this, focus| {
            keyboard_only(this, &focus)
        })
        .relative()
        .group(ARTWORK_PRESS_GROUP)
        .map(|this| match frame {
            ArtworkFrame::Disc => this
                .flex_none()
                .size(px(side))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center(),
            ArtworkFrame::Plate => this.size_full(),
            ArtworkFrame::Tile => this
                .flex_none()
                .size(px(side))
                .rounded(px(corner))
                .active(|s| pressed_scale(s, CONTROL_PRESS_SCALE)),
        })
        .when(enabled, |this| this.cursor_pointer())
        .when_some(self.tip.take(), |this, text| {
            this.tooltip(tooltip(text, &p))
        })
        .children(self.backing.take())
        .children(wash)
        .children(std::mem::take(&mut self.content))
        .children(scrim)
        .when(focused, |this| {
            this.child(focus_ring(p.form_accent, corner, false))
        })
    }
}
