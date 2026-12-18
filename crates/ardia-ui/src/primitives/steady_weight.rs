use gpui::{Div, FontWeight, ParentElement, SharedString, Styled, div};

pub fn steady_weight_label(
    text: impl Into<SharedString>,
    weight: FontWeight,
    widest: FontWeight,
) -> Div {
    let text = text.into();
    div()
        .relative()
        .flex_none()
        .whitespace_nowrap()
        .child(div().invisible().font_weight(widest).child(text.clone()))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .font_weight(weight)
                .child(text),
        )
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::{Arc, Mutex};

    use super::*;
    use gpui::{
        Bounds, Context, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
        InteractiveElement, IntoElement, LineLayout, NoopTextSystem, Pixels, PlatformTextSystem,
        Render, RenderGlyphParams, Result, Size, TestAppContext, TestDispatcher, TextRenderingMode,
        Window,
    };

    use crate::look::Palette;
    use crate::primitives::list::ListRow;

    struct WeightedWidths {
        noop: NoopTextSystem,
        weights: Mutex<Vec<FontWeight>>,
    }

    impl WeightedWidths {
        fn weight_of(&self, font_id: FontId) -> FontWeight {
            self.weights.lock().expect("the font weights")[font_id.0]
        }
    }

    impl PlatformTextSystem for WeightedWidths {
        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
            self.noop.add_fonts(fonts)
        }

        fn all_font_names(&self) -> Vec<String> {
            self.noop.all_font_names()
        }

        fn font_id(&self, descriptor: &Font) -> Result<FontId> {
            let mut weights = self.weights.lock().expect("the font weights");
            let index = weights
                .iter()
                .position(|weight| *weight == descriptor.weight)
                .unwrap_or_else(|| {
                    weights.push(descriptor.weight);
                    weights.len() - 1
                });
            Ok(FontId(index))
        }

        fn font_metrics(&self, font_id: FontId) -> FontMetrics {
            self.noop.font_metrics(font_id)
        }

        fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
            self.noop.typographic_bounds(font_id, glyph_id)
        }

        fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
            self.noop.advance(font_id, glyph_id)
        }

        fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
            self.noop.glyph_for_char(font_id, ch)
        }

        fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
            self.noop.glyph_raster_bounds(params)
        }

        fn rasterize_glyph(
            &self,
            params: &RenderGlyphParams,
            raster_bounds: Bounds<DevicePixels>,
        ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
            self.noop.rasterize_glyph(params, raster_bounds)
        }

        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            let mut line = self.noop.layout_line(text, font_size, runs);
            let weight = runs
                .first()
                .map_or(FontWeight::NORMAL, |run| self.weight_of(run.font_id));
            line.width *= weight.0 / FontWeight::NORMAL.0;
            line
        }

        fn recommended_rendering_mode(
            &self,
            font_id: FontId,
            font_size: Pixels,
        ) -> TextRenderingMode {
            self.noop.recommended_rendering_mode(font_id, font_size)
        }
    }

    struct Picker {
        selected: usize,
        p: Palette,
    }

    impl Render for Picker {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = &self.p;
            div().flex().flex_col().items_start().child(
                div().flex().children(
                    ["Notes", "Reading List", "Chat"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, title)| {
                            ListRow::compact_tab(
                                SharedString::from(format!("panel-tab-{index}")),
                                title,
                                index == self.selected,
                                p,
                            )
                            .debug_selector(move || format!("panel-tab-{index}"))
                        }),
                ),
            )
        }
    }

    fn tab_edges(visual: &mut gpui::VisualTestContext) -> Vec<f32> {
        ["panel-tab-0", "panel-tab-1", "panel-tab-2"]
            .into_iter()
            .flat_map(|name| {
                let bounds = visual
                    .debug_bounds(name)
                    .unwrap_or_else(|| panic!("{name} is painted"));
                [f32::from(bounds.left()), f32::from(bounds.right())]
            })
            .collect()
    }

    #[test]
    fn choosing_another_panel_tab_leaves_every_tab_where_it_was() {
        let text = Arc::new(WeightedWidths {
            noop: NoopTextSystem::new(),
            weights: Mutex::default(),
        });
        let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text);
        let state = crate::mock::fresh_state();
        let p = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark).p;
        let (picker, visual) = cx.add_window_view(|_, _| Picker { selected: 0, p });
        visual.run_until_parked();
        picker.update(visual, |_, cx| cx.notify());
        visual.run_until_parked();
        let chosen = tab_edges(visual);
        picker.update(visual, |picker, cx| {
            picker.selected = 1;
            cx.notify();
        });
        visual.run_until_parked();
        let other = tab_edges(visual);
        assert_eq!(
            chosen, other,
            "a tab moved or resized when another tab was chosen"
        );
        cx.quit();
    }
}
