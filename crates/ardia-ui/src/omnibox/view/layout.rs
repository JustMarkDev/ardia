use super::*;
use crate::omnibox::frame::WINDOW_MARGIN;
use crate::window::caption_buttons::page_top_clear_of_corner;

fn device_scale(c: &Chrome) -> f32 {
    f32::from_bits(c.ui.scale_bits) * crate::scale::current()
}

pub(super) fn snap(c: &Chrome, height: f32) -> f32 {
    crate::scale::snap_to_device(height, device_scale(c))
}

fn border_width(c: &Chrome) -> f32 {
    snap(c, HAIRLINE).max(1.0 / device_scale(c))
}

pub fn field_height(c: &Chrome, variant: Variant) -> f32 {
    let field = field_row_height(variant, c.state.settings.compact_toolbar);
    2.0 * border_width(c) + snap(c, field)
}

pub fn list_room(c: &Chrome, variant: Variant) -> f32 {
    let top = snap(c, panel_frame(c, variant, true).top);
    (snap(c, c.layout.height) - top - panel_height(c, variant, 0.0)).max(0.0)
}

fn mic_width(look: &Look) -> f32 {
    if look.glass { GO_HEIGHT } else { MIC_BOX }
}

pub(super) fn fit_toolbar(c: &Chrome, mut frame: Frame, reach: f32) -> Frame {
    let minimum =
        CHIP_HEIGHT + GO_HEIGHT + mic_width(c.look) + 4. * COMPACT_PAD + 2. * border_width(c);
    if reach < minimum + 2. * WINDOW_MARGIN {
        let page = c.layout.page();
        let rightmost = c.layout.width - WINDOW_MARGIN - minimum;
        frame.left = page.x.min(rightmost).max(WINDOW_MARGIN);
        frame.width = (page.right() - frame.left - WINDOW_MARGIN).max(minimum);
        frame.top = page_top_clear_of_corner(c.layout, frame.left, frame.width, page.y);
    } else if frame.width < minimum {
        frame.left -= minimum - frame.width;
        frame.width = minimum;
    }
    frame
}

#[derive(IntoElement)]
pub(super) struct Footer {
    pub(super) look: Look,
    pub(super) emit: crate::msg::Emit,
    width: f32,
    pub(super) hero: bool,
    pub(super) label: SharedString,
    pub(super) enabled: bool,
    pub(super) live: bool,
}

pub(super) fn footer(c: &Chrome, hero: bool, width: f32, panel: Option<&CommandPanel>) -> Footer {
    let inset = if hero { snap(c, HERO_INSET) } else { 0. };
    Footer {
        look: c.look.clone(),
        emit: c.emit.clone(),
        width: snap(c, width) - 2. * (border_width(c) + inset),
        hero,
        label: destination_label(panel.and_then(CommandPanel::chosen)).into(),
        enabled: panel.map_or(!hero, CommandPanel::go_enabled),
        live: panel.is_some(),
    }
}

impl gpui::RenderOnce for Footer {
    fn render(self, window: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let measure = |text: SharedString, size, weight| {
            let mut style = window.text_style();
            style.font_weight = weight;
            let run = style.to_run(text.len());
            let line = window
                .text_system()
                .layout_line(text, px(size), &[run], None);
            crate::scale::points(line.width).ceil()
        };
        let mut padding = if self.hero {
            [BOTTOM_HERO_LEFT, BOTTOM_HERO_RIGHT]
        } else {
            [BOTTOM_LEFT, BOTTOM_RIGHT]
        };
        let text = crate::i18n::t("Open a tab or file");
        let border = if self.look.glass { 0. } else { 2. };
        let chip = CHIP_LEFT + CHIP_RIGHT + CHIP_GAP + CHIP_GLYPH_BOX + border;
        let add = chip + measure(text.into(), font_panel(), FontWeight::NORMAL);
        let label = measure(self.label.clone(), font_title(), FontWeight::SEMIBOLD);
        let go = GO_MIN_WIDTH.max(label + 2. * GO_PAD_X + GO_GAP + GO_GLYPH_BOX);
        let room = self.width - mic_width(&self.look) - COMPACT_PAD - 2.;
        let add_room = room - padding.iter().sum::<f32>() - GO_BEFORE - go;
        let compact_go = add_room < CHIP_HEIGHT;
        let icon_only = compact_go && label + CHIP_HEIGHT + 5. * COMPACT_PAD > room;
        if compact_go {
            padding.fill(COMPACT_PAD);
        }
        let add = add_chip(&self, add_room < add);
        let go = go_button(&self, compact_go, icon_only);
        bottom_row(&self, padding, add, go)
    }
}
