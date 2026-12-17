use super::*;
use std::sync::OnceLock;

pub(super) struct Article {
    site: &'static str,
    pub title: &'static str,
    summary: &'static str,
    sky: RgbaColor,
}

pub(super) const NOTES: Article = Article {
    site: "Field Notes",
    title: "Along the Pacific Coast",
    summary: "Two days on the trail between Big Sur and the sea.",
    sky: art::ARTICLE_SKY_COAST,
};

pub(super) const TRIP: Article = Article {
    site: "Wanderlog",
    title: "Three days in Lisbon",
    summary: "From the bakeries of Alfama to the hills above the Tagus.",
    sky: art::ARTICLE_SKY_CITY,
};

pub(super) fn toolbar(dark: bool, tint: [RgbaColor; 2]) -> ToolbarInk {
    let base = art::MOCK_SITE_HEADER[usize::from(dark)];
    let color = base.mix(tint[0], 0.45);
    let roles = site_toolbar_roles(color);
    ToolbarInk {
        background: Some(color),
        text: roles.text,
        secondary: roles.secondary,
        icon: roles.icon,
        divider: roles.divider,
    }
}

pub(super) fn corner(width: f32) -> f32 {
    width * 16. / 900.
}

pub(super) fn landscape(k: Kit, width: f32, article: &Article) -> Div {
    static COAST: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    let coast = COAST.get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Svg,
            include_bytes!("../../../assets/onboarding/coast.svg").to_vec(),
        ))
    });
    let sky = article.sky;
    let [top, bottom] = k.look.tint;
    let radius = px(corner(width) * k.g.s);
    div()
        .flex_none()
        .w(px(width * k.g.s))
        .h(px(width * k.g.s * 260. / 900.))
        .rounded(radius)
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(c(top.mix(sky, 0.48)), 0.),
            gpui::linear_color_stop(c(bottom.mix(sky, 0.25)), 1.),
        ))
        .child(
            gpui::img(coast.clone())
                .size_full()
                .object_fit(gpui::ObjectFit::Fill)
                .rounded(radius),
        )
}

pub(super) fn paper(look: &MockLook) -> RgbaColor {
    look.page.mix(look.tint[1], 0.12)
}

pub(super) fn page(
    k: Kit,
    a: &Article,
    top: f32,
    width: f32,
    extra: Option<AnyElement>,
) -> AnyElement {
    let s = k.g.s;
    let look = k.look;
    let column = width * 0.9;
    let header = look.site.background.unwrap_or(look.page);
    let ink = look.ink.mix(look.tint[0], 0.06);
    let nav = ["Journal", "Places", "About"];
    let skip = if width < 310. {
        3
    } else {
        usize::from(width < 410.)
    };
    k.page_fill(top, paper(look))
        .overflow_hidden()
        .child(
            div()
                .h(px(54. * s))
                .map(|el| k.page_header(el))
                .bg(c(header))
                .flex()
                .items_center()
                .justify_between()
                .px(px((width - column) * 0.5 * s))
                .child(k.label(LARGE, ink, FontWeight::SEMIBOLD, a.site))
                .child(
                    div().flex().gap(px(space::XL * s)).children(
                        nav.into_iter()
                            .skip(skip)
                            .map(|n| k.label(CAPTION, look.ink_dim, FontWeight::NORMAL, n)),
                    ),
                ),
        )
        .child(
            div()
                .w(px(column * s))
                .mx_auto()
                .pt(px(space::L * s))
                .flex()
                .flex_col()
                .gap(px(space::S * s))
                .child(landscape(k, column, a))
                .child(
                    k.label(
                        (width * 0.044).clamp(16., 32.),
                        ink,
                        FontWeight::SEMIBOLD,
                        a.title,
                    )
                    .mt(px(space::M * s)),
                )
                .child(
                    div()
                        .font_family(ui_font())
                        .text_size(px(BODY * s))
                        .line_height(px(19. * s))
                        .text_color(c(look.ink_dim))
                        .child(a.summary),
                )
                .children(extra),
        )
        .into_any_element()
}
