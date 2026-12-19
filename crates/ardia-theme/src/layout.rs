use serde::{Deserialize, Serialize};

pub const CARD_INSET: f32 = 9.0;
pub const DEFAULT_WINDOW_CORNER_RADIUS: f32 = 16.0;
pub const PAGE_FRAME_MIN: u8 = 0;
pub const PAGE_FRAME_MAX: u8 = 12;
pub const PAGE_FRAME_DEFAULT: u8 = 9;
pub const SPLIT_MIN_GAP: f32 = 2.0;
pub const MIN_PEEK_GAP: f32 = 1.0;
pub const PEEK_EDGE_STRIP: f32 = 3.0;
pub const TAB_DRAG_EDGE_STRIP: f32 = 8.0;
pub const PEEK_HOLD_SLACK: f32 = 40.0;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 190.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 160.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 400.0;
pub const MIN_WINDOW_WIDTH: f32 = 500.0;
pub const LITTLE_ARDIA_DEFAULT_SIZE: [f32; 2] = [900.0, 640.0];
pub const LITTLE_ARDIA_MIN_SIZE: [f32; 2] = [420.0, 300.0];
pub const LITTLE_ARDIA_MAX_SHARE: f32 = 0.8;
pub const LITTLE_ARDIA_BAR_HEIGHT: f32 = 38.0;

pub fn card_inset() -> f32 {
    crate::dev_tokens::f32_or(crate::dev_tokens::TokenSlot::CardInset, CARD_INSET)
}

pub fn window_corner_radius() -> f32 {
    crate::dev_tokens::f32_or(
        crate::dev_tokens::TokenSlot::WindowCornerRadius,
        DEFAULT_WINDOW_CORNER_RADIUS,
    )
}

const SIDEBAR_PAGE_ROOM: f32 = MIN_WINDOW_WIDTH - DEFAULT_SIDEBAR_WIDTH;

pub fn sidebar_width_limit(window_width: Option<f32>) -> f32 {
    match window_width {
        Some(width) if width.is_finite() && width > 0.0 => (width - SIDEBAR_PAGE_ROOM)
            .floor()
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH),
        _ => SIDEBAR_MAX_WIDTH,
    }
}

pub fn shown_sidebar_width(saved: f32, window_width: Option<f32>) -> f32 {
    saved.min(sidebar_width_limit(window_width))
}

pub fn little_ardia_size(saved: [f32; 2], visible: [f32; 2]) -> [f32; 2] {
    let fit = |i: usize| {
        let cap = (visible[i] * LITTLE_ARDIA_MAX_SHARE).max(LITTLE_ARDIA_MIN_SIZE[i]);
        saved[i].clamp(LITTLE_ARDIA_MIN_SIZE[i], cap)
    };
    [fit(0), fit(1)]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRules {
    pub borderless_mode: bool,
    pub zero_in_full_screen: bool,
    pub full_screen: bool,
    pub menu_bar_shown: bool,
    pub zero_when_tabs_hidden: bool,
    pub tabs_hidden: bool,
}

pub fn page_frame_inset(page_frame: f32, rules: FrameRules) -> f32 {
    let removed_in_full_screen = if rules.full_screen && rules.zero_in_full_screen {
        !rules.menu_bar_shown
    } else {
        rules.full_screen && rules.tabs_hidden && rules.zero_when_tabs_hidden
    };
    if rules.borderless_mode || removed_in_full_screen {
        0.0
    } else {
        page_frame.clamp(f32::from(PAGE_FRAME_MIN), f32::from(PAGE_FRAME_MAX))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeekFrame {
    pub left: f32,
    pub top: f32,
    pub bottom: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageFrame {
    pub inset: f32,
    pub radius: f32,
    pub split_gap: f32,
    pub dock_gap: f32,
    pub peek: PeekFrame,
}

impl PageFrame {
    pub fn concentric(inset: f32, window_radius: f32) -> Self {
        let inset = inset.max(0.0);
        let corner = (window_radius.max(0.0) - inset).max(0.0);
        Self::with_corner(inset, concentric_radius(window_radius, inset), corner)
    }

    pub fn default_window(inset: f32) -> Self {
        Self::concentric(inset, window_corner_radius())
    }

    fn with_corner(inset: f32, radius: f32, corner: f32) -> Self {
        let peek_gap = inset.max(MIN_PEEK_GAP);
        PageFrame {
            inset,
            radius,
            split_gap: inset.max(SPLIT_MIN_GAP),
            dock_gap: (inset - sidebar::INSET).max(0.0),
            peek: PeekFrame {
                left: peek_gap,
                top: peek_gap,
                bottom: peek_gap,
                radius: (corner + inset - peek_gap).max(0.0),
            },
        }
    }

    pub fn docked_card_left(&self, sidebar_width: f32) -> f32 {
        sidebar_width + self.dock_gap
    }

    pub fn card_left_at(&self, dock_progress: f32, sidebar_width: f32) -> f32 {
        self.inset
            + (self.docked_card_left(sidebar_width) - self.inset) * dock_progress.clamp(0.0, 1.0)
    }

    pub fn edge_watch_band(&self) -> f32 {
        PEEK_EDGE_STRIP
    }

    pub fn peek_hold_width(&self, sidebar_width: f32) -> f32 {
        self.peek.left + sidebar_width + PEEK_HOLD_SLACK
    }
}

pub fn concentric_radius(outer_radius: f32, gap: f32) -> f32 {
    if gap <= 0.0 {
        0.0
    } else {
        (outer_radius.max(0.0) - gap).max(0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SidebarTextSize(u8);

impl Default for SidebarTextSize {
    fn default() -> Self {
        SidebarTextSize::DEFAULT
    }
}

impl SidebarTextSize {
    pub const MIN_POINTS: u8 = 11;
    pub const MAX_POINTS: u8 = 20;
    pub const DEFAULT: SidebarTextSize = SidebarTextSize(13);
    pub const LARGE: SidebarTextSize = SidebarTextSize(15);
    pub const LARGER: SidebarTextSize = SidebarTextSize(17);
    pub const PRESETS: [(SidebarTextSize, &'static str); 3] = [
        (SidebarTextSize::DEFAULT, "default"),
        (SidebarTextSize::LARGE, "large"),
        (SidebarTextSize::LARGER, "larger"),
    ];

    pub fn of_points(points: f64) -> Option<SidebarTextSize> {
        let range = f64::from(Self::MIN_POINTS)..=f64::from(Self::MAX_POINTS);
        (points.is_finite() && points.fract() == 0.0 && range.contains(&points))
            .then_some(SidebarTextSize(points as u8))
    }

    pub fn nearest(points: f64) -> SidebarTextSize {
        if !points.is_finite() {
            return SidebarTextSize::DEFAULT;
        }
        let clamped = points
            .round()
            .clamp(f64::from(Self::MIN_POINTS), f64::from(Self::MAX_POINTS));
        SidebarTextSize(clamped as u8)
    }

    pub fn of_name(name: &str) -> Option<SidebarTextSize> {
        Self::PRESETS
            .iter()
            .find(|(_, preset)| *preset == name)
            .map(|(size, _)| *size)
    }

    pub fn name(self) -> Option<&'static str> {
        Self::PRESETS
            .iter()
            .find(|(size, _)| *size == self)
            .map(|(_, name)| *name)
    }

    pub fn all() -> impl Iterator<Item = SidebarTextSize> {
        (Self::MIN_POINTS..=Self::MAX_POINTS).map(SidebarTextSize)
    }

    pub const fn pt(self) -> u8 {
        self.0
    }

    pub fn stepped(self, by: i32) -> SidebarTextSize {
        Self::nearest(f64::from(self.0) + f64::from(by))
    }

    pub fn fraction(self) -> f32 {
        f32::from(self.0 - Self::MIN_POINTS) / f32::from(Self::MAX_POINTS - Self::MIN_POINTS)
    }

    pub fn at_fraction(fraction: f32) -> SidebarTextSize {
        let span = f64::from(Self::MAX_POINTS - Self::MIN_POINTS);
        Self::nearest(f64::from(Self::MIN_POINTS) + f64::from(fraction.clamp(0.0, 1.0)) * span)
    }

    pub fn scale(self) -> f32 {
        f32::from(self.0) / f32::from(Self::DEFAULT.0)
    }

    pub fn points(self, value: f32) -> f32 {
        if self == SidebarTextSize::DEFAULT {
            value
        } else {
            (value * self.scale()).round()
        }
    }

    pub fn icon_points(self, value: f32) -> f32 {
        if self == SidebarTextSize::DEFAULT {
            value
        } else {
            (value * self.scale() / 2.0).round() * 2.0
        }
    }

    pub fn clear_divider_height(self) -> f32 {
        21.0 + f32::from(self.0) - f32::from(Self::DEFAULT.0)
    }
}

impl Serialize for SidebarTextSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.name() {
            Some(name) => serializer.serialize_str(name),
            None => serializer.serialize_u8(self.0),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SidebarTextSizeWire {
    Name(String),
    Points(f64),
}

impl<'de> Deserialize<'de> for SidebarTextSize {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let size = match SidebarTextSizeWire::deserialize(deserializer)? {
            SidebarTextSizeWire::Name(name) => SidebarTextSize::of_name(&name),
            SidebarTextSizeWire::Points(points) => SidebarTextSize::of_points(points),
        };
        size.ok_or_else(|| {
            serde::de::Error::custom(
                "sidebar text size must be default, large, larger or a whole number of points from 11 to 20",
            )
        })
    }
}

pub mod sidebar {
    pub const HEADER: f32 = 46.0;
    pub const INSET: f32 = super::CARD_INSET;
    pub const PINNED_TOP: f32 = 54.0;
    pub const PINNED_TILE_HEIGHT: f32 = 41.0;
    pub const PINNED_TILE_GAP: f32 = 6.0;
    pub const ROW_RADIUS: f32 = 10.0;
    pub const PINNED_TILE_RADIUS: f32 = ROW_RADIUS;
    pub const PINNED_RESTING_HAIRLINE: f32 = 0.5;
    pub const ROW_HEIGHT: f32 = 34.0;
    pub const ROW_GAP: f32 = 3.0;
    pub const ROW_PITCH: f32 = ROW_HEIGHT + ROW_GAP;
    pub const ROW_CONTENT_LEFT: f32 = 9.0;
    pub const ROW_TRAILING: f32 = 6.0;
    pub const ROW_FAVICON: f32 = 16.0;
    pub const ROW_TITLE_GAP: f32 = 5.0;
    pub const DIA_ROW_TITLE_GAP: f32 = 7.0;
    pub const ROW_SELECTED_HAIRLINE: f32 = 0.5;
    pub const GROUP_INDENT: f32 = 16.0;
    pub const GROUP_BORDER: f32 = 0.5;
    pub const GROUP_INSET: f32 = 3.0;
    pub const SCROLL_EDGE_LINE: f32 = 1.0;
    pub const FOOTER_HEIGHT: f32 = 41.0;
    pub const SWITCHER_BAND_HEIGHT: f32 = 28.0;
    pub const SWITCHER_DOT: f32 = 6.0;
    pub const SWITCHER_ITEM: f32 = 12.0;
    pub const SWITCHER_ALPHA_SELECTED: f32 = 0.85;
    pub const SWITCHER_ALPHA_HOVERED: f32 = 0.4;
    pub const SWITCHER_ALPHA_REST: f32 = 0.2;
    pub const PROFILE_NAME_MIN_TRUNCATED: f32 = 52.0;
    pub const SPINNER_SIZE: f32 = 12.0;

    pub const MINIMALISM_ROW_HEIGHT: f32 = 28.0;
    pub const MINIMALISM_ROW_GAP: f32 = 2.0;
    pub const MINIMALISM_PINNED_TILE_HEIGHT: f32 = 34.0;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RowMetrics {
        pub row_height: f32,
        pub row_gap: f32,
        pub pinned_height: f32,
    }

    impl RowMetrics {
        pub const BASE: RowMetrics = RowMetrics {
            row_height: ROW_HEIGHT,
            row_gap: ROW_GAP,
            pinned_height: PINNED_TILE_HEIGHT,
        };

        pub fn of(minimalism: bool, text_size: super::SidebarTextSize) -> RowMetrics {
            RowMetrics::of_with(crate::theme_look::themed_metrics(), minimalism, text_size)
        }

        pub fn of_with(
            themed: Option<crate::theme_look::LookMetrics>,
            minimalism: bool,
            text_size: super::SidebarTextSize,
        ) -> RowMetrics {
            let pick = |own: Option<f32>, stock: f32, minimal: f32| match own {
                Some(own) if (own - stock).abs() > f32::EPSILON => own,
                _ if minimalism => minimal,
                _ => stock,
            };
            let base = RowMetrics {
                row_height: pick(
                    themed.map(|m| m.row_height),
                    ROW_HEIGHT,
                    MINIMALISM_ROW_HEIGHT,
                ),
                row_gap: pick(themed.map(|m| m.row_gap), ROW_GAP, MINIMALISM_ROW_GAP),
                pinned_height: pick(
                    themed.map(|m| m.pinned_height),
                    PINNED_TILE_HEIGHT,
                    MINIMALISM_PINNED_TILE_HEIGHT,
                ),
            };
            let scale = text_size.scale();
            if scale == 1.0 {
                return base;
            }
            RowMetrics {
                row_height: (base.row_height * scale).round(),
                row_gap: (base.row_gap * scale).round(),
                pinned_height: (base.pinned_height * scale).round(),
            }
        }
    }

    thread_local! {
        static METRICS: std::cell::Cell<RowMetrics> = const { std::cell::Cell::new(RowMetrics::BASE) };
    }

    pub fn set_row_metrics(metrics: RowMetrics) -> bool {
        METRICS.with(|cell| cell.replace(metrics) != metrics)
    }

    pub fn row_metrics() -> RowMetrics {
        METRICS.with(std::cell::Cell::get)
    }

    pub fn row_height() -> f32 {
        row_metrics().row_height
    }

    pub fn row_gap() -> f32 {
        row_metrics().row_gap
    }

    pub fn row_pitch() -> f32 {
        let m = row_metrics();
        m.row_height + m.row_gap
    }

    pub fn pinned_tile_height() -> f32 {
        row_metrics().pinned_height
    }

    pub fn group_radius() -> f32 {
        crate::tokens::radius::card().min(crate::tokens::capsule(row_height()))
    }

    pub fn group_inner_radius() -> f32 {
        crate::tokens::concentric(group_radius(), GROUP_BORDER)
    }

    pub fn row_radius(height: f32) -> f32 {
        (height / 3.0).min(ROW_RADIUS)
    }

    pub fn header_of(address_bar_in_sidebar: bool, lights_y: f32) -> f32 {
        if address_bar_in_sidebar {
            HEADER
        } else {
            HEADER - (super::lights::CENTER[1] - lights_y)
        }
    }

    pub fn first_row_top(address_bar_in_sidebar: bool, lights_y: f32) -> f32 {
        header_of(address_bar_in_sidebar, lights_y) + (PINNED_TOP - HEADER)
    }

    pub fn row_top(index: usize, first_row_top: f32) -> f32 {
        first_row_top + index as f32 * ROW_PITCH
    }
}

pub mod lights {
    use super::{CARD_INSET, LITTLE_ARDIA_BAR_HEIGHT};

    pub const X: f32 = 25.0;
    pub const BELOW_CARD_TOP: f32 = 21.0;
    pub const CENTER: [f32; 2] = [X, CARD_INSET + BELOW_CARD_TOP];
    pub const SETTINGS_CENTER: [f32; 2] = [25.0, 26.0];
    pub const ARC_CENTER: [f32; 2] = [25.0, 24.0];
    pub const TOP_STRIP_CENTER: [f32; 2] = [20.75, 20.75];
    pub const DIA_SIDEBAR_CENTERS: [[f32; 2]; 3] = [[24.75, 26.75], [47.75, 26.75], [70.75, 26.75]];
    pub const LITTLE_ARDIA_CENTER: [f32; 2] = [20.0, LITTLE_ARDIA_BAR_HEIGHT / 2.0];
    pub const REACH: f32 = 80.0;

    pub fn center(frame: f32, compact: bool) -> [f32; 2] {
        let lift = if compact {
            super::toolbar::compact_lift(&super::toolbar::COMPACT)
        } else {
            0.0
        };
        [X, frame + BELOW_CARD_TOP - lift]
    }
}

pub mod toolbar {
    pub const BUTTON_GAP: f32 = crate::tokens::space::XS;
    pub const BUTTON_PITCH: f32 = REGULAR.button_pitch();

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ToolbarRow {
        pub height: f32,
        pub center: f32,
        pub button: f32,
        pub button_radius: f32,
        pub field: f32,
        pub field_radius: f32,
        pub field_button: f32,
        pub field_button_radius: f32,
        pub extension_button: f32,
        pub item_gap: f32,
    }

    impl ToolbarRow {
        pub const fn button_pitch(&self) -> f32 {
            self.button + self.item_gap
        }

        pub const fn icon_centers(&self, sidebar_toggle: bool) -> [f32; 4] {
            let pitch = self.button_pitch();
            let first = if sidebar_toggle { 21.0 } else { 21.0 - pitch };
            [
                first,
                first + pitch,
                first + 2.0 * pitch,
                first + 3.0 * pitch,
            ]
        }

        pub const fn field_left(&self, sidebar_toggle: bool) -> f32 {
            self.icon_centers(sidebar_toggle)[3] + self.button / 2.0 + self.item_gap
        }

        pub const fn field_button_inset(&self) -> f32 {
            crate::tokens::centered_inset(self.field, self.field_button)
        }
    }

    pub const REGULAR: ToolbarRow = ToolbarRow {
        height: 41.0,
        center: 21.2,
        button: crate::tokens::icon_button::TOOLBAR.box_size,
        button_radius: crate::tokens::radius::TOOLBAR,
        field: 30.0,
        field_radius: crate::tokens::radius::CONTROL,
        field_button: 24.0,
        field_button_radius: crate::tokens::concentric(crate::tokens::radius::CONTROL, 3.),
        extension_button: crate::tokens::icon_button::TOOLBAR.box_size,
        item_gap: BUTTON_GAP,
    };

    pub const COMPACT: ToolbarRow = ToolbarRow {
        height: 28.0,
        center: 14.0,
        button: 22.0,
        button_radius: crate::tokens::radius::BADGE,
        field: 22.0,
        field_radius: crate::tokens::radius::BADGE,
        field_button: 18.0,
        field_button_radius: crate::tokens::concentric(crate::tokens::radius::BADGE, 2.),
        extension_button: 22.0,
        item_gap: crate::tokens::space::XXS,
    };

    pub const ICON_CENTERS: [f32; 4] = REGULAR.icon_centers(true);
    pub const GLYPH: f32 = crate::tokens::icon_button::TOOLBAR.glyph;
    pub const STOP_GLYPH: f32 = 20.0;
    pub const BREADCRUMB_X: f32 = REGULAR.field_left(true) + crate::tokens::space::M;
    pub const EXTENSION_ICON: f32 = 16.0;

    pub const fn row(compact: bool) -> &'static ToolbarRow {
        if compact { &COMPACT } else { &REGULAR }
    }

    pub fn themed_row(compact: bool) -> ToolbarRow {
        use crate::tokens::{capsule, icon_button, radius};
        let stock = *row(compact);
        let scale = if compact { 0.5 } else { 1.0 };
        let field_radius = (radius::field() * scale).min(capsule(stock.field));
        ToolbarRow {
            button_radius: (radius::toolbar() * scale).min(capsule(stock.button)),
            field_radius,
            field_button_radius: icon_button::nested_radius(
                field_radius,
                stock.field_button_inset(),
                stock.field_button,
            ),
            ..stock
        }
    }

    pub fn live_row(compact: bool) -> ToolbarRow {
        use crate::dev_tokens::{TokenSlot, f32_or};
        let stock = themed_row(compact);
        let slot = if compact {
            TokenSlot::ToolbarCompactHeight
        } else {
            TokenSlot::ToolbarRegularHeight
        };
        ToolbarRow {
            height: f32_or(slot, stock.height),
            ..stock
        }
    }

    pub fn regular_height() -> f32 {
        live_row(false).height
    }

    pub fn compact_height() -> f32 {
        live_row(true).height
    }

    pub fn compact_lift(row: &ToolbarRow) -> f32 {
        ((REGULAR.center - row.center) * 2.0).round() / 2.0
    }

    pub fn url_field_top(row: &ToolbarRow) -> f32 {
        row.center - row.field / 2.0
    }
}

pub mod panel {
    pub const INSET: f32 = 16.0;
    pub const RADIUS: f32 = crate::tokens::radius::CARD;
    pub const ROW_INSET: f32 = 6.0;
    pub const ROW_PADDING: f32 = INSET - ROW_INSET;
    pub fn row_radius() -> f32 {
        crate::tokens::concentric(crate::tokens::radius::card(), ROW_INSET)
    }
    pub fn footer_radius() -> f32 {
        crate::tokens::radius::card().min(crate::tokens::capsule(ROW_HEIGHT))
    }
    pub const ROW_HEIGHT: f32 = 32.0;
    pub const ICON_SLOT: f32 = 20.0;
    pub const ICON_SIZE: f32 = 13.0;
    pub const ICON_GAP: f32 = 10.0;
    pub const TEXT_COLUMN: f32 = INSET + ICON_SLOT + ICON_GAP;
    pub const LIST_PADDING: f32 = INSET - (ROW_HEIGHT - ICON_SLOT) / 2.0;
    pub const HEADER_GAP: f32 = 8.0;
    pub const SEPARATOR_GAP: f32 = 5.0;
    pub const POPOVER_MARGIN: f32 = 8.0;
    pub const NATIVE_POINTER_CLEARANCE: f32 = 48.0;

    pub fn inset() -> f32 {
        crate::dev_tokens::f32_or(crate::dev_tokens::TokenSlot::PanelInset, INSET)
    }

    pub fn radius() -> f32 {
        crate::dev_tokens::f32_or(crate::dev_tokens::TokenSlot::PanelRadius, RADIUS)
    }

    pub fn row_height() -> f32 {
        crate::dev_tokens::f32_or(crate::dev_tokens::TokenSlot::PanelRowHeight, ROW_HEIGHT)
    }
}

pub mod command_bar {
    pub const FOOTER_EDGE: f32 = 14.0;
    pub const NTP_RADIUS: f32 =
        crate::tokens::hairline::PANEL + FOOTER_EDGE + crate::tokens::pill_height::BAR / 2.0;
    pub const NTP_HEIGHT: f32 = 112.0;
    pub const NTP_MIN_X: f32 = 14.0;
}

pub mod tab_strip {
    pub const CARD_TOP: f32 = 42.0;
    pub const ITEM_HEIGHT: f32 = 32.0;
    pub const TAB_MIN_WITH_FAVICON: f32 = 32.0;
    pub const TAB_MIN_SHARED_FAVICON: f32 = 64.0;
    pub const TAB_MIN_SELECTED: f32 = 128.0;
    pub const EDGE_FADE: f32 = 88.0;
    pub const GROUP_GAP: f32 = 8.0;

    pub fn card_top() -> f32 {
        crate::dev_tokens::f32_or(crate::dev_tokens::TokenSlot::TabStripCardTop, CARD_TOP)
    }

    pub fn item_height() -> f32 {
        crate::dev_tokens::f32_or(
            crate::dev_tokens::TokenSlot::TabStripItemHeight,
            ITEM_HEIGHT,
        )
    }
}

pub mod split_target {
    pub const REST: [f32; 2] = [0.132, 0.383];
    pub const HOVERED: [f32; 2] = [0.241, 0.69];
    pub const RADIUS: f32 = crate::tokens::radius::SHEET;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rules_follow_borderless_and_full_screen_flags() {
        let off = FrameRules::default();
        assert_eq!(page_frame_inset(9.0, off), 9.0);
        assert_eq!(
            page_frame_inset(
                9.0,
                FrameRules {
                    borderless_mode: true,
                    ..off
                }
            ),
            0.0
        );
        assert_eq!(
            page_frame_inset(
                9.0,
                FrameRules {
                    zero_in_full_screen: true,
                    full_screen: true,
                    ..off
                }
            ),
            0.0
        );
        assert_eq!(
            page_frame_inset(
                9.0,
                FrameRules {
                    zero_in_full_screen: true,
                    ..off
                }
            ),
            9.0
        );
        assert_eq!(
            page_frame_inset(
                5.0,
                FrameRules {
                    zero_when_tabs_hidden: true,
                    tabs_hidden: true,
                    ..off
                }
            ),
            5.0
        );
        assert_eq!(
            page_frame_inset(
                5.0,
                FrameRules {
                    zero_when_tabs_hidden: true,
                    full_screen: true,
                    ..off
                }
            ),
            5.0
        );
        assert_eq!(
            page_frame_inset(
                5.0,
                FrameRules {
                    zero_when_tabs_hidden: true,
                    full_screen: true,
                    tabs_hidden: true,
                    ..off
                }
            ),
            0.0
        );
        assert_eq!(page_frame_inset(40.0, off), 12.0);
    }

    #[test]
    fn remove_keeps_the_frame_while_the_menu_bar_is_shown_in_full_screen_4778() {
        let remove = FrameRules {
            zero_in_full_screen: true,
            zero_when_tabs_hidden: true,
            full_screen: true,
            tabs_hidden: true,
            ..FrameRules::default()
        };
        assert_eq!(page_frame_inset(4.0, remove), 0.0);
        let shown = FrameRules {
            menu_bar_shown: true,
            ..remove
        };
        assert_eq!(page_frame_inset(4.0, shown), 4.0);
        let tabs_only = FrameRules {
            zero_in_full_screen: false,
            ..shown
        };
        assert_eq!(page_frame_inset(4.0, tabs_only), 0.0);
    }

    #[test]
    fn the_page_corner_nests_in_the_window_corner_at_every_frame() {
        let radius = |inset: f32, window: f32| PageFrame::concentric(inset, window).radius;
        assert_eq!(radius(0.0, 16.0), 0.0);
        assert_eq!(radius(1.0, 16.0), 15.0);
        assert_eq!(radius(4.0, 16.0), 12.0);
        assert_eq!(radius(9.0, 16.0), 7.0);
        assert_eq!(radius(12.0, 16.0), 4.0);
        assert_eq!(radius(9.0, 26.0), 17.0);
        assert_eq!(radius(9.0, 0.0), 0.0);
        assert_eq!(radius(20.0, 16.0), 0.0);
        for frame in PAGE_FRAME_MIN..=PAGE_FRAME_MAX {
            let inset = f32::from(frame);
            let page = PageFrame::concentric(inset, 16.0);
            if frame > 0 {
                assert_eq!(page.radius + page.inset, 16.0, "frame {frame}");
            }
            assert_eq!(page.peek.radius + page.peek.left, 16.0, "frame {frame}");
        }
        assert_eq!(PageFrame::default_window(9.0).radius, 7.0);
        assert_eq!(concentric_radius(16.0, 0.0), 0.0);
        assert_eq!(concentric_radius(16.0, -3.0), 0.0);
    }

    #[test]
    fn peek_and_split_gaps_never_collapse() {
        let zero = PageFrame::default_window(0.0);
        assert_eq!(
            (zero.peek.left, zero.peek.top, zero.peek.bottom),
            (1.0, 1.0, 1.0)
        );
        assert_eq!(zero.split_gap, 2.0);
        let wide = PageFrame::default_window(12.0);
        assert_eq!(wide.split_gap, 12.0);
        assert_eq!(wide.dock_gap, 3.0);
        assert_eq!(wide.docked_card_left(190.0), 193.0);
        assert_eq!(
            PageFrame::default_window(9.0).docked_card_left(190.0),
            190.0
        );
        assert_eq!(PageFrame::default_window(4.0).edge_watch_band(), 3.0);
        assert_eq!(PageFrame::default_window(12.0).edge_watch_band(), 3.0);
        assert_eq!(PageFrame::default_window(9.0).peek_hold_width(190.0), 239.0);
    }

    #[test]
    fn a_theme_sets_row_metrics_that_minimalism_and_text_size_keep() {
        use super::sidebar::RowMetrics;
        let themed = Some(crate::theme_look::LookMetrics {
            row_height: 30.0,
            row_gap: 3.0,
            pinned_height: 41.0,
        });
        let plain = RowMetrics::of_with(themed, false, SidebarTextSize::DEFAULT);
        assert_eq!((plain.row_height, plain.row_gap), (30.0, 3.0));
        let minimal = RowMetrics::of_with(themed, true, SidebarTextSize::DEFAULT);
        assert_eq!(
            (minimal.row_height, minimal.row_gap, minimal.pinned_height),
            (30.0, 2.0, 34.0),
            "a themed value wins over minimalism, an untouched one takes minimalism's"
        );
        let larger = RowMetrics::of_with(themed, false, SidebarTextSize::LARGER);
        assert_eq!(larger.row_height, (30.0_f32 * 17.0 / 13.0).round());
    }

    #[test]
    fn row_metrics_follow_minimalism_and_sidebar_text_size() {
        use sidebar::RowMetrics;
        let m = |min, size| {
            let r = RowMetrics::of(min, size);
            (r.row_height, r.row_gap, r.pinned_height)
        };
        assert_eq!(m(false, SidebarTextSize::DEFAULT), (34.0, 3.0, 41.0));
        assert_eq!(m(false, SidebarTextSize::LARGE), (39.0, 3.0, 47.0));
        assert_eq!(m(false, SidebarTextSize::LARGER), (44.0, 4.0, 54.0));
        assert_eq!(m(true, SidebarTextSize::DEFAULT), (28.0, 2.0, 34.0));
        assert_eq!(m(true, SidebarTextSize::LARGE), (32.0, 2.0, 39.0));
        assert_eq!(m(true, SidebarTextSize::LARGER), (37.0, 3.0, 44.0));
        assert!(sidebar::set_row_metrics(RowMetrics::of(
            true,
            SidebarTextSize::DEFAULT
        )));
        assert_eq!(sidebar::row_pitch(), 30.0);
        assert!(!sidebar::set_row_metrics(RowMetrics::of(
            true,
            SidebarTextSize::DEFAULT
        )));
        sidebar::set_row_metrics(RowMetrics::BASE);
        assert_eq!(sidebar::row_height(), sidebar::ROW_HEIGHT);
    }

    #[test]
    fn sidebar_text_size_keeps_preset_names_and_takes_whole_points_from_11_to_20() {
        use serde_json::{Value, from_value, json, to_value};
        for (size, name, points) in [
            (SidebarTextSize::DEFAULT, "default", 13),
            (SidebarTextSize::LARGE, "large", 15),
            (SidebarTextSize::LARGER, "larger", 17),
        ] {
            assert_eq!(size.pt(), points);
            assert_eq!(to_value(size).ok(), Some(json!(name)));
            assert_eq!(from_value::<SidebarTextSize>(json!(name)).ok(), Some(size));
            assert_eq!(
                from_value::<SidebarTextSize>(json!(points)).ok(),
                Some(size)
            );
        }
        for points in [11, 12, 14, 16, 18, 19, 20] {
            let size = from_value::<SidebarTextSize>(json!(points)).expect("whole points");
            assert_eq!((size.pt(), size.name()), (points, None));
            assert_eq!(to_value(size).ok(), Some(json!(points)));
            assert_eq!(
                from_value::<SidebarTextSize>(json!(f64::from(points))).ok(),
                Some(size)
            );
        }
        for bad in [
            json!(10),
            json!(21),
            json!(0),
            json!(-13),
            json!(14.5),
            json!(1e300),
            json!("huge"),
            json!("Default"),
            json!("14"),
            json!(""),
            json!(null),
            json!(true),
            json!([13]),
            json!({"pt": 13}),
        ] {
            assert!(from_value::<SidebarTextSize>(bad.clone()).is_err(), "{bad}");
        }
        for bad in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -0.5,
            10.999,
            20.001,
        ] {
            assert_eq!(SidebarTextSize::of_points(bad), None, "{bad}");
        }
        assert_eq!(SidebarTextSize::default(), SidebarTextSize::DEFAULT);
        assert_eq!(
            to_value(SidebarTextSize::default()).ok(),
            Some(Value::from("default"))
        );
    }

    #[test]
    fn sidebar_text_size_clamps_steps_and_maps_the_slider_track() {
        let nearest = SidebarTextSize::nearest;
        assert_eq!(nearest(f64::NAN), SidebarTextSize::DEFAULT);
        assert_eq!(nearest(f64::INFINITY), SidebarTextSize::DEFAULT);
        assert_eq!(nearest(-40.0).pt(), 11);
        assert_eq!(nearest(400.0).pt(), 20);
        assert_eq!(nearest(14.4).pt(), 14);
        assert_eq!(SidebarTextSize::DEFAULT.stepped(1).pt(), 14);
        assert_eq!(SidebarTextSize::DEFAULT.stepped(-5).pt(), 11);
        assert_eq!(SidebarTextSize::LARGER.stepped(9).pt(), 20);
        let all: Vec<u8> = SidebarTextSize::all().map(SidebarTextSize::pt).collect();
        assert_eq!(all, (11..=20).collect::<Vec<u8>>());
        for size in SidebarTextSize::all() {
            assert_eq!(SidebarTextSize::at_fraction(size.fraction()), size);
        }
        assert_eq!(
            SidebarTextSize::at_fraction(f32::NAN),
            SidebarTextSize::DEFAULT
        );
        assert_eq!(SidebarTextSize::at_fraction(-1.0).pt(), 11);
        assert_eq!(SidebarTextSize::at_fraction(2.0).pt(), 20);
    }

    #[test]
    fn every_sidebar_text_size_scales_rows_icons_and_titles_without_clipping() {
        use sidebar::RowMetrics;
        let mut last: Option<(f32, f32, f32, f32)> = None;
        for size in SidebarTextSize::all() {
            let title = size.points(13.0);
            let icon = size.icon_points(sidebar::ROW_FAVICON);
            let plain = RowMetrics::of_with(None, false, size);
            let minimal = RowMetrics::of_with(None, true, size);
            assert_eq!(title, f32::from(size.pt()), "{size:?}");
            assert_eq!(
                icon % 2.0,
                0.0,
                "{size:?} icon lands on whole device pixels"
            );
            assert!(
                plain.row_height >= title * 2.0 + 2.0,
                "{size:?} rows hold a title with room"
            );
            assert!(
                minimal.row_height >= (title * 1.25 + 6.0).max(icon + 6.0),
                "{size:?} minimalism rows hold a title line and its favicon"
            );
            assert!(
                plain.row_height - icon >= 12.0,
                "{size:?} favicon fits its row"
            );
            assert!(plain.pinned_height > plain.row_height, "{size:?}");
            assert!(plain.row_gap >= 2.0 && minimal.row_gap >= 2.0, "{size:?}");
            assert!(size.clear_divider_height() >= title + 6.0, "{size:?}");
            let shown = (title, icon, plain.row_height, size.clear_divider_height());
            if let Some(before) = last {
                assert!(shown.0 > before.0 && shown.1 >= before.1, "{size:?}");
                assert!(shown.2 > before.2 && shown.3 > before.3, "{size:?}");
            }
            last = Some(shown);
        }
        let m = |size: SidebarTextSize| {
            let r = RowMetrics::of_with(None, false, size);
            (
                r.row_height,
                r.row_gap,
                r.pinned_height,
                size.icon_points(16.0),
            )
        };
        assert_eq!(m(SidebarTextSize::nearest(11.0)), (29.0, 3.0, 35.0, 14.0));
        assert_eq!(m(SidebarTextSize::DEFAULT), (34.0, 3.0, 41.0, 16.0));
        assert_eq!(m(SidebarTextSize::nearest(14.0)), (37.0, 3.0, 44.0, 18.0));
        assert_eq!(m(SidebarTextSize::nearest(20.0)), (52.0, 5.0, 63.0, 24.0));
        assert_eq!(SidebarTextSize::nearest(11.0).clear_divider_height(), 19.0);
        assert_eq!(SidebarTextSize::nearest(20.0).clear_divider_height(), 28.0);
    }

    #[test]
    fn sidebar_metrics_follow_the_dia_measurements() {
        assert_eq!(sidebar::ROW_PITCH, 37.0);
        assert_eq!(sidebar::row_radius(34.0), 10.0);
        assert_eq!(sidebar::row_radius(24.0), 8.0);
        assert_eq!(lights::CENTER, [25.0, 30.0]);
        assert_eq!(lights::center(9.0, false), [25.0, 30.0]);
        assert_eq!(lights::center(0.0, false), [25.0, 21.0]);
        assert_eq!(lights::center(9.0, true), [25.0, 23.0]);
        assert_eq!(sidebar::header_of(false, 30.0), 46.0);
        assert_eq!(sidebar::header_of(false, 21.0), 37.0);
        assert_eq!(sidebar::first_row_top(false, 30.0), 54.0);
        assert_eq!(SidebarTextSize::LARGE.clear_divider_height(), 23.0);
        assert_eq!(SidebarTextSize::LARGER.points(13.0), 17.0);
        assert_eq!(SidebarTextSize::LARGE.icon_points(16.0), 18.0);
    }

    #[test]
    fn panel_grid_lands_titles_on_one_column() {
        assert_eq!(panel::TEXT_COLUMN, 46.0);
        assert_eq!(panel::LIST_PADDING, 10.0);
        assert_eq!(panel::row_radius(), 6.0);
        assert_eq!(panel::ROW_PADDING, 10.0);
    }

    #[test]
    fn sidebar_width_limits_keep_page_room() {
        assert_eq!(sidebar_width_limit(None), 400.0);
        assert_eq!(sidebar_width_limit(Some(500.0)), 190.0);
        assert_eq!(sidebar_width_limit(Some(300.0)), 160.0);
        assert_eq!(sidebar_width_limit(Some(f32::NAN)), 400.0);
        assert_eq!(shown_sidebar_width(233.3, Some(1512.0)), 233.3);
    }

    #[test]
    fn little_ardia_fits_inside_eighty_percent_of_the_screen() {
        assert_eq!(
            little_ardia_size([2400.0, 1300.0], [1512.0, 949.0]),
            [1209.6, 759.2]
        );
        assert_eq!(
            little_ardia_size([900.0, 640.0], [1512.0, 949.0]),
            [900.0, 640.0]
        );
        assert_eq!(
            little_ardia_size([100.0, 100.0], [1512.0, 949.0]),
            [420.0, 300.0]
        );
    }
}
