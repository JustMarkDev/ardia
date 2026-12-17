#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum TokenSlot {
    SpaceXxs,
    SpaceXs,
    SpaceS,
    SpaceM,
    SpaceMl,
    SpaceL,
    SpaceXl,
    SpaceXxl,
    SpaceXxxl,
    SpaceHuge,
    RadiusHair,
    RadiusBadge,
    RadiusControl,
    RadiusCard,
    RadiusPanel,
    RadiusSheet,
    RadiusToolbar,
    RadiusChrome,
    RadiusPinned,
    RadiusHero,
    TypeBadge,
    TypeTiny,
    TypeCaption,
    TypeSmall,
    TypeBody,
    TypeTitle,
    TypeLarge,
    TypeDisplay,
    TypeHero,
    GlassProfileShare,
    GlassTintLift,
    GlassControlFillShare,
    GlassControlStrength,
    GlassPanelTintShare,
    GlassPanelStrength,
    GlassShadowControlScale,
    GlassShadowPanelScale,
    DurationFastMs,
    DurationBaseMs,
    DurationSlowMs,
    DurationLongMs,
    HoverInMs,
    HoverOutMs,
    PeekInMs,
    SpringSidebarResponse,
    SpringSidebarDamping,
    SpringSnappyResponse,
    SpringSnappyDamping,
    SpringSmoothResponse,
    SpringSmoothDamping,
    SpringPillResponse,
    SpringPillDamping,
    CardInset,
    WindowCornerRadius,
    ToolbarRegularHeight,
    ToolbarCompactHeight,
    PanelInset,
    PanelRadius,
    PanelRowHeight,
    TabStripCardTop,
    TabStripItemHeight,
    MetricsRowHeight,
    MetricsRowGap,
    MetricsPinnedHeight,
    MetricsSidebarWidth,
    Count,
}

pub const SLOT_COUNT: usize = TokenSlot::Count as usize;

const PX: (f32, f32) = (0.0, 1024.0);
const RADIUS: (f32, f32) = (0.0, 256.0);
const POINTS: (f32, f32) = (4.0, 128.0);
const SHARE: (f32, f32) = (0.0, 1.0);
const SCALE: (f32, f32) = (0.0, 8.0);
const MILLIS: (f32, f32) = (0.0, 10_000.0);
const RESPONSE: (f32, f32) = (0.01, 5.0);
const DAMPING: (f32, f32) = (0.05, 4.0);

const SLOTS: [(TokenSlot, &str, (f32, f32)); SLOT_COUNT] = [
    (TokenSlot::SpaceXxs, "space.xxs", PX),
    (TokenSlot::SpaceXs, "space.xs", PX),
    (TokenSlot::SpaceS, "space.s", PX),
    (TokenSlot::SpaceM, "space.m", PX),
    (TokenSlot::SpaceMl, "space.ml", PX),
    (TokenSlot::SpaceL, "space.l", PX),
    (TokenSlot::SpaceXl, "space.xl", PX),
    (TokenSlot::SpaceXxl, "space.xxl", PX),
    (TokenSlot::SpaceXxxl, "space.xxxl", PX),
    (TokenSlot::SpaceHuge, "space.huge", PX),
    (TokenSlot::RadiusHair, "radius.hair", RADIUS),
    (TokenSlot::RadiusBadge, "radius.badge", RADIUS),
    (TokenSlot::RadiusControl, "radius.control", RADIUS),
    (TokenSlot::RadiusCard, "radius.card", RADIUS),
    (TokenSlot::RadiusPanel, "radius.panel", RADIUS),
    (TokenSlot::RadiusSheet, "radius.sheet", RADIUS),
    (TokenSlot::RadiusToolbar, "radius.toolbar", RADIUS),
    (TokenSlot::RadiusChrome, "radius.chrome", RADIUS),
    (TokenSlot::RadiusPinned, "radius.pinned", RADIUS),
    (TokenSlot::RadiusHero, "radius.hero", RADIUS),
    (TokenSlot::TypeBadge, "type_size.badge", POINTS),
    (TokenSlot::TypeTiny, "type_size.tiny", POINTS),
    (TokenSlot::TypeCaption, "type_size.caption", POINTS),
    (TokenSlot::TypeSmall, "type_size.small", POINTS),
    (TokenSlot::TypeBody, "type_size.body", POINTS),
    (TokenSlot::TypeTitle, "type_size.title", POINTS),
    (TokenSlot::TypeLarge, "type_size.large", POINTS),
    (TokenSlot::TypeDisplay, "type_size.display", POINTS),
    (TokenSlot::TypeHero, "type_size.hero", POINTS),
    (TokenSlot::GlassProfileShare, "glass.profile_share", SHARE),
    (TokenSlot::GlassTintLift, "glass.tint_lift", SHARE),
    (
        TokenSlot::GlassControlFillShare,
        "glass.control_fill_share",
        SHARE,
    ),
    (
        TokenSlot::GlassControlStrength,
        "glass.control_strength",
        SHARE,
    ),
    (
        TokenSlot::GlassPanelTintShare,
        "glass.panel_tint_share",
        SHARE,
    ),
    (TokenSlot::GlassPanelStrength, "glass.panel_strength", SHARE),
    (
        TokenSlot::GlassShadowControlScale,
        "glass.shadow_control_scale",
        SCALE,
    ),
    (
        TokenSlot::GlassShadowPanelScale,
        "glass.shadow_panel_scale",
        SCALE,
    ),
    (TokenSlot::DurationFastMs, "motion.fast_ms", MILLIS),
    (TokenSlot::DurationBaseMs, "motion.base_ms", MILLIS),
    (TokenSlot::DurationSlowMs, "motion.slow_ms", MILLIS),
    (TokenSlot::DurationLongMs, "motion.long_ms", MILLIS),
    (TokenSlot::HoverInMs, "motion.hover_in_ms", MILLIS),
    (TokenSlot::HoverOutMs, "motion.hover_out_ms", MILLIS),
    (TokenSlot::PeekInMs, "motion.peek_in_ms", MILLIS),
    (
        TokenSlot::SpringSidebarResponse,
        "spring.sidebar_response",
        RESPONSE,
    ),
    (
        TokenSlot::SpringSidebarDamping,
        "spring.sidebar_damping",
        DAMPING,
    ),
    (
        TokenSlot::SpringSnappyResponse,
        "spring.snappy_response",
        RESPONSE,
    ),
    (
        TokenSlot::SpringSnappyDamping,
        "spring.snappy_damping",
        DAMPING,
    ),
    (
        TokenSlot::SpringSmoothResponse,
        "spring.smooth_response",
        RESPONSE,
    ),
    (
        TokenSlot::SpringSmoothDamping,
        "spring.smooth_damping",
        DAMPING,
    ),
    (
        TokenSlot::SpringPillResponse,
        "spring.pill_response",
        RESPONSE,
    ),
    (TokenSlot::SpringPillDamping, "spring.pill_damping", DAMPING),
    (TokenSlot::CardInset, "layout.card_inset", PX),
    (
        TokenSlot::WindowCornerRadius,
        "layout.window_corner_radius",
        RADIUS,
    ),
    (
        TokenSlot::ToolbarRegularHeight,
        "layout.toolbar_regular_height",
        PX,
    ),
    (
        TokenSlot::ToolbarCompactHeight,
        "layout.toolbar_compact_height",
        PX,
    ),
    (TokenSlot::PanelInset, "layout.panel_inset", PX),
    (TokenSlot::PanelRadius, "layout.panel_radius", RADIUS),
    (TokenSlot::PanelRowHeight, "layout.panel_row_height", PX),
    (TokenSlot::TabStripCardTop, "layout.tab_strip_card_top", PX),
    (
        TokenSlot::TabStripItemHeight,
        "layout.tab_strip_item_height",
        PX,
    ),
    (
        TokenSlot::MetricsRowHeight,
        "metrics.row_height",
        (24.0, 56.0),
    ),
    (TokenSlot::MetricsRowGap, "metrics.row_gap", (0.0, 12.0)),
    (
        TokenSlot::MetricsPinnedHeight,
        "metrics.pinned_height",
        (28.0, 72.0),
    ),
    (
        TokenSlot::MetricsSidebarWidth,
        "metrics.sidebar_width",
        (160.0, 400.0),
    ),
];

const ALIASES: [(&str, TokenSlot); 2] = [
    ("window_corner_radius", TokenSlot::WindowCornerRadius),
    ("radius.window_corner_radius", TokenSlot::WindowCornerRadius),
];

impl TokenSlot {
    pub fn all() -> impl Iterator<Item = TokenSlot> {
        SLOTS.iter().map(|(slot, _, _)| *slot)
    }

    pub const fn name(self) -> &'static str {
        SLOTS[self as usize].1
    }

    pub const fn range(self) -> (f32, f32) {
        SLOTS[self as usize].2
    }

    pub fn from_name(name: &str) -> Option<TokenSlot> {
        SLOTS
            .iter()
            .find(|(_, given, _)| *given == name)
            .map(|(slot, _, _)| *slot)
            .or_else(|| {
                ALIASES
                    .iter()
                    .find(|(given, _)| *given == name)
                    .map(|(_, slot)| *slot)
            })
    }
}
