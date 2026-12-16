use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::system::TEXT_MEASUREMENT;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui::{FontId, SharedString, TextRun, Window};

use super::forms::pop_up_metrics as m;
use crate::primitives::tokens::{space, spacing, type_size};
use crate::scale::px;

pub(super) fn plain_width_of_widest(choices: &[SharedString], window: &mut Window) -> Option<f32> {
    if choices.is_empty() {
        return None;
    }
    type WidthKey = (FontId, u32, u32, u32, u64);
    thread_local! {
        static WIDTHS: RefCell<HashMap<WidthKey, f32>> = RefCell::default();
    }
    let font = window.text_style().font();
    let font_size = px(type_size::body());
    let mut hasher = DefaultHasher::new();
    choices.hash(&mut hasher);
    let key = (
        window.text_system().resolve_font(&font),
        f32::from(font_size).to_bits(),
        crate::scale::current().to_bits(),
        window.scale_factor().to_bits(),
        hasher.finish(),
    );
    let widest = WIDTHS.with(|cache| {
        if let Some(width) = cache.borrow().get(&key) {
            return *width;
        }
        let widest = choices
            .iter()
            .map(|choice| {
                let run = TextRun {
                    len: choice.len(),
                    font: font.clone(),
                    color: hsla(TEXT_MEASUREMENT),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    choice.clone(),
                    font_size,
                    std::slice::from_ref(&run),
                    None,
                );
                crate::scale::points(shaped.width).ceil()
            })
            .fold(0.0, f32::max);
        let mut cache = cache.borrow_mut();
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(key, widest);
        widest
    });
    let insets = spacing(space::S + space::XS + space::XXS);
    Some((widest + insets + m::PLAIN_GLYPH_BOX.0).min(m::PLAIN_MAX_WIDTH))
}
