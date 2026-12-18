use super::IconElement;
use crate::primitives::symbol_glyphs::glyph_bounds;
use gpui::{
    App, Bounds, Element, GlobalElementId, InspectorElementId, LayoutId, Pixels, SharedString,
    Style, TimedTransformation, Transformation, TransformationMatrix, Window, size,
};

impl Element for IconElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(self.size.into(), self.size.into()),
            flex_shrink: 0.0,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.color.a <= 0.0 {
            return;
        }
        if let Some((glyph, fit)) = self.fitted_symbol(window) {
            let placed = glyph_bounds(bounds, &glyph, window.scale_factor(), self.centres_ink);
            let painted = match (&self.pieces, self.spin) {
                (Some(pieces), _) => {
                    self.paint_pieces(pieces, glyph, (bounds, placed), fit, window)
                }
                (None, spin) => match spin {
                    Some(turn) => window.paint_animated_image_mask(
                        placed,
                        glyph.image,
                        0,
                        TimedTransformation::rotation(turn, Transformation::default())
                            .with_max_fps(30.0),
                        self.color,
                        cx,
                    ),
                    None => window.paint_image_mask(
                        placed,
                        glyph.image,
                        0,
                        TransformationMatrix::unit(),
                        self.color,
                    ),
                },
            };
            match painted {
                Ok(()) => return,
                Err(error) => log::debug!("symbol {} failed to paint: {error}", self.icon.key()),
            }
        }
        let painted = window.paint_svg(
            bounds,
            SharedString::new_static(self.icon.key()),
            Some(self.icon.svg().as_bytes()),
            TransformationMatrix::unit(),
            self.color,
            cx,
        );
        if let Err(error) = painted {
            log::debug!("icon {} failed to paint: {error}", self.icon.key());
        }
    }
}
