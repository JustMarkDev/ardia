mod artwork;
mod buttons;
mod calibration;
mod colors;
mod forms;
mod foundations;
mod geometry;
mod glass;
mod links;
mod motion;
mod onboarding;
mod radii;
mod sidebar;
mod site;
mod surfaces;

use ardia_state::TabId;
use ardia_theme::tokens::icon_button;
use ardia_theme::{ProfileColor, Theme, ThemeFamily};
use gpui::{
    App, ClickEvent, Context, Div, FontWeight, IntoElement, Render, RenderOnce, SharedString,
    Window, div, prelude::*,
};

use super::PageKind;
use super::shell::PAGE_WIDTH;
use crate::look::{Look, Palette};
use crate::primitives::controls::{Checkbox, PushButton, Segmented, profile_swatch};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{HAIRLINE, radius, space, type_size};
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::ChromeLayout;
use glass::GlassPreview;

#[derive(IntoElement)]
pub(super) struct GalleryPage {
    tab: TabId,
    layout: ChromeLayout,
    initial: Section,
    glass: GlassPreview,
}

pub(super) fn section_anchor(url: &str) -> Option<&'static str> {
    let (_, anchor) = url.split_once('#')?;
    if ["glass", "liquid glass", "liquid%20glass", "liquid-glass"]
        .iter()
        .any(|slug| anchor.eq_ignore_ascii_case(slug))
    {
        return Some("glass");
    }
    let normalized = anchor
        .to_ascii_lowercase()
        .replace("%20", " ")
        .replace("%26", "&")
        .replace('-', " ");
    let anchor = match normalized.as_str() {
        "tokens" | "foundations" => "Typography",
        "glyphs" => "Iconography",
        "radius" | "borders" => "Shape",
        "layout" | "spacing" | "spacing layout" => "Spacing & Layout",
        "icons" => "Icon Buttons",
        "forms" => "Selection Controls",
        "site" => "Site Controls",
        "surfaces" => "Overlays",
        "badges" | "keycaps" | "badges keycaps" => "Badges & Keycaps",
        "glass playground" => return Some("glass-playground"),
        _ => &normalized,
    };
    COMPONENTS
        .iter()
        .chain(FOUNDATIONS)
        .chain(PATTERNS)
        .find(|(_, label)| label.eq_ignore_ascii_case(anchor))
        .map(|(_, label)| *label)
}

impl GalleryPage {
    pub(super) fn new(c: &Chrome, tab: &ardia_state::tabs::Tab) -> Self {
        let anchor = section_anchor(&tab.url).unwrap_or_default();
        Self {
            tab: tab.id.clone(),
            layout: *c.layout,
            initial: COMPONENTS
                .iter()
                .chain(FOUNDATIONS)
                .chain(PATTERNS)
                .find(|(_, label)| label.eq_ignore_ascii_case(anchor))
                .map_or(
                    match anchor {
                        "glass" => Section::Toolbar,
                        "glass-playground" => Section::Playground,
                        _ => Section::Buttons,
                    },
                    |(section, _)| *section,
                ),
            glass: GlassPreview {
                native_dark: c.look.surface().dark,
                enabled: matches!(anchor, "glass" | "glass-playground") || c.look.glass,
                tint: 0,
            },
        }
    }
}

impl RenderOnce for GalleryPage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let layout = self.layout;
        let entity = window.use_keyed_state(
            SharedString::from(format!(
                "component-gallery:{}:{:?}:{}",
                self.tab, self.initial, self.glass.native_dark
            )),
            cx,
            |_, _| Gallery {
                section: self.initial,
                ..Gallery::new(self.glass, layout)
            },
        );
        entity.update(cx, |gallery, _| gallery.layout = layout);
        entity
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Section {
    Buttons,
    Icons,
    Sidebar,
    Site,
    Forms,
    Menus,
    Surfaces,
    Onboarding,
    Glyphs,
    Colors,
    Shape,
    Typography,
    Spacing,
    Elevation,
    Materials,
    Motion,
    Inputs,
    Badges,
    Lists,
    Feedback,
    Toolbar,
    Settings,
    Playground,
    Calibration,
}

const COMPONENTS: &[(Section, &str)] = &[
    (Section::Buttons, "Buttons"),
    (Section::Icons, "Icon Buttons"),
    (Section::Inputs, "Inputs"),
    (Section::Forms, "Selection Controls"),
    (Section::Menus, "Menus"),
    (Section::Lists, "Lists"),
    (Section::Surfaces, "Overlays"),
    (Section::Feedback, "Feedback"),
    (Section::Badges, "Badges & Keycaps"),
];

const PATTERNS: &[(Section, &str)] = &[
    (Section::Sidebar, "Sidebar"),
    (Section::Site, "Site Controls"),
    (Section::Toolbar, "Toolbar"),
    (Section::Settings, "Settings"),
    (Section::Onboarding, "Onboarding"),
];

const FOUNDATIONS: &[(Section, &str)] = &[
    (Section::Typography, "Typography"),
    (Section::Colors, "Colors"),
    (Section::Spacing, "Spacing & Layout"),
    (Section::Shape, "Shape"),
    (Section::Elevation, "Elevation"),
    (Section::Materials, "Materials"),
    (Section::Calibration, "Calibration"),
    (Section::Motion, "Motion"),
    (Section::Glyphs, "Iconography"),
];

const CATEGORIES: [&[(Section, &str)]; 3] = [FOUNDATIONS, COMPONENTS, PATTERNS];

impl Section {
    fn category(self) -> usize {
        CATEGORIES
            .iter()
            .position(|group| group.iter().any(|(section, _)| *section == self))
            .unwrap_or(1)
    }
}

#[derive(Default)]
struct Disclosures {
    colors: bool,
    site: bool,
}

struct Gallery {
    section: Section,
    remembered: [Section; 3],
    layout: ChromeLayout,
    site: site::SiteState,
    glass: GlassPreview,
    dark: bool,
    contrast: bool,
    comparison: glass::Comparison,
    demo_page: usize,
    profile: ProfileColor,
    color_filter: usize,
    playback: motion::Playback,
    layout_size: usize,
    last: Option<&'static str>,
    button_state: buttons::ButtonState,
    expanded: Disclosures,
    step: i32,
    form: forms::FormState,
    surface: surfaces::SurfaceState,
    sidebar: sidebar::SidebarState,
    onboarding: onboarding::Choices,
}

fn stack() -> Div {
    div().flex().flex_col().gap(px(space::M)).flex_none()
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(space::L))
}

fn caption(p: &Palette, text: impl Into<SharedString>) -> Div {
    TextRole::Supporting
        .apply(div())
        .text_color(p.panel_text.supporting)
        .child(text.into())
}

fn group(p: &Palette, title: &'static str, detail: impl Into<SharedString>, content: Div) -> Div {
    let surface = content
        .p(px(space::XL))
        .bg(p.group_fill)
        .rounded(px(radius::card()));
    titled(p, title, detail, surface)
}

fn titled(
    p: &Palette,
    title: &'static str,
    detail: impl Into<SharedString>,
    surface: impl IntoElement,
) -> Div {
    stack()
        .child(
            row()
                .justify_between()
                .child(TextRole::Label.apply(div()).child(title))
                .child(caption(p, detail)),
        )
        .child(surface)
}

fn button_group(
    p: &Palette,
    title: &'static str,
    detail: impl Into<SharedString>,
    content: Div,
) -> Div {
    group(
        p,
        title,
        detail,
        content.min_h(px(icon_button::TOOLBAR.box_size)),
    )
    .flex_1()
    .min_w(px(240.))
    .max_w_full()
}

fn sample(title: &'static str, control: impl IntoElement, p: &Palette) -> Div {
    stack()
        .items_center()
        .min_w(px(space::HUGE * 3.))
        .child(control)
        .child(caption(p, title))
}

impl Gallery {
    fn new(glass: GlassPreview, layout: ChromeLayout) -> Self {
        Self {
            section: Section::Buttons,
            remembered: [Section::Typography, Section::Buttons, Section::Sidebar],
            layout,
            site: Default::default(),
            glass,
            dark: glass.native_dark,
            contrast: false,
            comparison: Default::default(),
            demo_page: 1,
            profile: ProfileColor::Plum,
            color_filter: 0,
            playback: Default::default(),
            layout_size: 0,
            last: None,
            button_state: buttons::ButtonState::Enabled,
            expanded: Default::default(),
            step: 3,
            form: Default::default(),
            surface: Default::default(),
            sidebar: Default::default(),
            onboarding: Default::default(),
        }
    }

    fn activate(
        cx: &Context<Self>,
        name: &'static str,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.last = Some(name);
            cx.notify();
        })
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::preset(ThemeFamily::Preset(self.profile), self.dark);
        let theme = if self.contrast {
            theme.high_contrast()
        } else {
            theme
        };
        let available = crate::look::liquid_glass_available()
            && !self.contrast
            && !crate::look::system_increase_contrast();
        let tint = (self.glass.enabled && available).then_some(self.glass.tint_amount());
        let look = Look::gallery(theme, tint);
        let p = &look.p;
        let theme_picker = Segmented::new("gallery-appearance", usize::from(self.dark), p)
            .option("Light", None)
            .option("Dark", None)
            .on_select(cx.processor(|this, selection: usize, _, cx| {
                this.dark = selection == 1;
                cx.notify();
            }));
        let scroll = div().id(("gallery-scroll", self.section as usize));
        #[cfg(feature = "preview")]
        let scroll = scroll.when_some(cx.try_global::<super::PreviewScroll>(), |div, handle| {
            div.track_scroll(&handle.0)
        });
        let current = self.section.category();
        let category = Segmented::new("gallery-category", current, p)
            .option("Foundations", None)
            .option("Components", None)
            .option("Patterns", None)
            .on_select(cx.processor(|this, index, _, cx| {
                if this.section != Section::Playground {
                    this.remembered[this.section.category()] = this.section;
                }
                this.surface.tooltip.above_hovered = false;
                this.last = None;
                this.section = this.remembered[index];
                cx.notify();
            }));
        let choices = CATEGORIES[current];
        let selected = choices
            .iter()
            .position(|(section, _)| self.section == *section)
            .unwrap_or_default();
        let sections = choices
            .iter()
            .fold(
                Segmented::new(("gallery-section", current), selected, p),
                |tabs, (_, name)| tabs.option(*name, None),
            )
            .on_select(cx.processor(move |this, selection: usize, _, cx| {
                this.surface.tooltip.above_hovered = false;
                this.last = None;
                this.section = choices[selection].0;
                cx.notify();
            }));
        let glass = Checkbox::new("gallery-glass", look.glass, "Liquid Glass", p)
            .disabled(!available)
            .on_toggle(cx.processor(|this, on, _, cx| {
                this.glass.enabled = on;
                cx.notify();
            }));
        let contrast = Checkbox::new("gallery-contrast", self.contrast, "High contrast", p)
            .on_toggle(cx.processor(|this, on, _, cx| {
                this.contrast = on;
                cx.notify();
            }));
        let backdrop = p.glass
            && window.composites_liquid_glass()
            && matches!(
                self.section,
                Section::Toolbar
                    | Section::Feedback
                    | Section::Playground
                    | Section::Sidebar
                    | Section::Site
                    | Section::Menus
                    | Section::Materials
                    | Section::Surfaces
            );
        let mut overlay = None;
        let content = match self.section {
            Section::Buttons => self.buttons(&look, cx),
            Section::Inputs => self.inputs(p, cx),
            Section::Lists => self.lists(p, cx),
            Section::Feedback => self.feedback(p, cx),
            Section::Badges => self.badges(p),
            Section::Settings => self.settings(p, cx),
            Section::Calibration => self.calibration(&look, window),
            Section::Playground => stack()
                .child(TextRole::Title.apply(div()).child("Glass playground"))
                .child(self.glass_comparison(&look, cx)),
            Section::Icons => self.icons(p, cx),
            Section::Site | Section::Toolbar => self.site(&look, cx, &mut overlay),
            Section::Forms => self.forms(p, cx),
            Section::Menus => self.menus(p, cx),
            Section::Surfaces => self.surfaces(p, cx),
            Section::Sidebar => self.sidebar(&look, window, cx),
            Section::Onboarding => self.onboarding(&look, cx),
            Section::Glyphs => self.glyphs(&look),
            Section::Colors => self.colors(&look.theme, p, cx),
            Section::Shape => stack()
                .gap(px(space::XXXL))
                .child(self.radii(p))
                .child(self.borders(p)),
            Section::Typography => self.typography(p),
            Section::Spacing => stack()
                .gap(px(space::XXXL))
                .child(self.spacing(p))
                .child(self.layout_examples(p, cx)),
            Section::Elevation => self.elevation(p),
            Section::Materials => self.materials(&look, cx),
            Section::Motion => self.motion(p, window, cx),
        };
        let title = row()
            .gap(px(space::XL))
            .child(
                TextRole::Display
                    .apply(div())
                    .child(PageKind::Components.title()),
            )
            .child(category);
        let tools = row()
            .child(glass)
            .child(contrast)
            .child(theme_picker)
            .child(
                PushButton::new("gallery-reset", "Reset examples", p).on_click(cx.listener(
                    |this, _, _, cx| {
                        *this = Self {
                            section: this.section,
                            remembered: this.remembered,
                            contrast: this.contrast,
                            dark: this.dark,
                            ..Self::new(
                                GlassPreview {
                                    tint: 0,
                                    ..this.glass
                                },
                                this.layout,
                            )
                        };
                        cx.notify();
                    },
                )),
            );
        let header = stack()
            .w_full()
            .max_w(px(PAGE_WIDTH))
            .gap(px(space::XL))
            .child(row().justify_between().child(title).child(tools))
            .child(self.material_tools(p, available, window, cx))
            .child(
                div()
                    .id("gallery-tabs")
                    .w_full()
                    .overflow_x_scroll()
                    .child(row().flex_nowrap().child(sections)),
            );
        let frame_radius = self.layout.frame.radius;
        let top_radius = if self.layout.toolbar > 0.0 {
            0.0
        } else {
            frame_radius
        };
        div()
            .id("component-gallery")
            .debug_selector(|| "component-gallery".into())
            .size_full()
            .rounded_t(px(top_radius))
            .rounded_b(px(frame_radius))
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(p.canvas())
            .text_color(p.text)
            .text_size(px(type_size::body()))
            .child(
                div()
                    .flex()
                    .justify_center()
                    .flex_none()
                    .w_full()
                    .pt(px(space::XXXL))
                    .px(px(space::XXXL))
                    .pb(px(space::XL))
                    .border_b(px(HAIRLINE))
                    .border_color(p.group_border)
                    .child(header),
            )
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .when(backdrop, |body| body.child(self.glass_backdrop(p)))
                    .child(
                        scroll.size_full().overflow_y_scroll().child(
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .p(px(space::XXXL))
                                .child(stack().w_full().max_w(px(PAGE_WIDTH)).child(content)),
                        ),
                    ),
            )
            .children(overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_gallery_foundations_have_distinct_deep_links() {
        for &(section, name) in FOUNDATIONS.iter().chain(COMPONENTS).chain(PATTERNS) {
            let url = format!("ardia://design-system#{}", name.to_lowercase());
            assert_eq!(section_anchor(&url), Some(name));
            assert_eq!(
                section.category() == 0,
                FOUNDATIONS.contains(&(section, name))
            );
        }
        assert_eq!(CATEGORIES.map(|group| group.len()), [9, 9, 5]);
        for (alias, name) in [
            ("layout", "Spacing & Layout"),
            ("spacing", "Spacing & Layout"),
            ("borders", "Shape"),
            ("radius", "Shape"),
            ("glyphs", "Iconography"),
            ("site", "Site Controls"),
            ("forms", "Selection Controls"),
            ("icons", "Icon Buttons"),
            ("surfaces", "Overlays"),
            ("badges%20%26%20keycaps", "Badges & Keycaps"),
        ] {
            assert_eq!(
                section_anchor(&format!("ardia://design-system#{alias}")),
                Some(name)
            );
        }
        for legacy in ["tokens", "foundations"] {
            assert_eq!(
                section_anchor(&format!("ardia://design-system#{legacy}")),
                Some("Typography")
            );
        }
    }
}
