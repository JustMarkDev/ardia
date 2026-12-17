use std::rc::Rc;
use std::sync::Arc;

use ardia_theme::layout::panel;
use ardia_theme::tokens::{card_brand, popover_width, radius, space};
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, Image, IntoElement, ParentElement,
    SharedString, Styled, Window, div, img, prelude::*,
};

use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{
    ActionTile, ActionTileSize, ButtonKind, Checkbox, CloseButton, IconButton, PANEL_CLOSE_BOX,
    PANEL_CLOSE_GLYPH, PushButton, tooltip,
};
use crate::primitives::icons::Icon;
use crate::primitives::list::ListRow;
use crate::primitives::shapes::{IconTile, IconTileSize};
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub type Change = Rc<dyn Fn(bool, &mut Window, &mut App)>;

pub const SITE_PANEL_WIDTH: f32 = 288.0;
pub const SITE_GAP: f32 = space::M;
pub const ACTION_HEIGHT: f32 = ActionTileSize::Action.height();
pub const EXTENSION_HEIGHT: f32 = ActionTileSize::Compact.height();
pub const SECTION_TOP: f32 = space::XL;
pub const SECTION_GAP: f32 = space::M;
pub const SETTING_HEIGHT: f32 = 42.0;
pub const SETTING_BADGE: f32 = IconTileSize::M.metrics().0;
pub const FOOTER_CONTROL: f32 = ActionTileSize::Compact.height();
pub const PERMISSION_WIDTH: f32 = popover_width::S;
pub const EXTERNAL_APP_WIDTH: f32 = popover_width::M;
pub const BLOCKED_POPUPS_WIDTH: f32 = popover_width::L;
pub const DEVICE_CHOOSER_WIDTH: f32 = popover_width::M;
pub const ENGINE_OFFER_WIDTH: f32 = popover_width::S;
pub const HIDDEN_ELEMENTS_WIDTH: f32 = popover_width::L;
pub const ZOOM_WIDTH: f32 = 236.0;
pub const ZOOM_BAR: f32 = 48.0;
pub const UNAVAILABLE_OPACITY: f32 = ardia_theme::tokens::opacity::DIMMED;
pub const PANEL_CLOSE_OFFSET: f32 = panel::INSET - (PANEL_CLOSE_BOX - PANEL_CLOSE_GLYPH) / 2.0;

pub fn caution() -> Hsla {
    crate::primitives::theme_bridge::hsla(ardia_theme::tokens::system::CAUTION_AMBER)
}

pub struct CardBadge {
    pub label: &'static str,
    pub fill: ardia_theme::RgbaColor,
}

pub fn card_badge(network: &str) -> CardBadge {
    let label = match network {
        "visa" => "VISA",
        "amex" => "AMEX",
        "discover" => "DISC",
        "diners" => "DC",
        "jcb" => "JCB",
        "unionpay" => "UP",
        _ => "",
    };
    CardBadge {
        label,
        fill: card_brand::fill(network),
    }
}

pub fn network_badge(host: &dyn crate::host::UiHost, network: &str) -> AnyElement {
    let badge = card_badge(network);
    let ring = 10.0;
    let white = crate::primitives::theme_bridge::hsla(card_brand::INK);
    let frame = div()
        .w(px(28.))
        .h(px(19.))
        .rounded(px(radius::badge()))
        .bg(crate::primitives::theme_bridge::hsla(badge.fill))
        .flex()
        .flex_row()
        .items_center()
        .justify_center();
    if network == "mastercard" {
        return frame
            .child(
                div()
                    .size(px(ring))
                    .rounded_full()
                    .bg(crate::primitives::theme_bridge::hsla(
                        card_brand::MASTERCARD_RED,
                    ))
                    .mr(px(-space::XS)),
            )
            .child(
                div()
                    .size(px(ring))
                    .rounded_full()
                    .bg(crate::primitives::theme_bridge::hsla(
                        card_brand::MASTERCARD_ORANGE,
                    ))
                    .opacity(ardia_theme::tokens::opacity::NEAR_OPAQUE),
            )
            .into_any_element();
    }
    if !badge.label.is_empty() {
        return frame
            .child(
                div()
                    .text_size(px(type_size::badge()))
                    .line_height(px(line_height::badge()))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .when(network == "visa", |this| this.italic())
                    .text_color(white)
                    .child(badge.label),
            )
            .into_any_element();
    }
    frame
        .child(symbol(
            host,
            "creditcard.fill",
            10.,
            14.,
            SymbolWeight::Regular,
            white,
        ))
        .into_any_element()
}

pub fn sym(c: &Chrome, name: &str, size: f32, frame: f32, color: Hsla) -> AnyElement {
    symbol(
        c.host.as_ref(),
        name,
        size,
        frame,
        SymbolWeight::Regular,
        color,
    )
}

pub fn sym_weight(
    c: &Chrome,
    name: &str,
    size: f32,
    frame: f32,
    weight: SymbolWeight,
    color: Hsla,
) -> AnyElement {
    symbol(c.host.as_ref(), name, size, frame, weight, color)
}

pub fn prompt_icon(c: &Chrome, name: &str) -> AnyElement {
    let p = c.p;
    IconTile::holding(sym(c, name, 13., 28., p.icon), p).into_any_element()
}

pub struct PromptBody {
    pub icons: Vec<&'static str>,
    pub image: Option<Arc<Image>>,
    pub title: SharedString,
    pub message: Option<SharedString>,
    pub detail: Vec<AnyElement>,
    pub buttons: Vec<AnyElement>,
}

pub fn prompt_body(c: &Chrome, body: PromptBody) -> AnyElement {
    let p = c.p;
    div()
        .p(px(panel::INSET))
        .flex()
        .flex_col()
        .min_h(px(0.))
        .child(
            div()
                .id("prompt-content")
                .flex()
                .flex_col()
                .min_h(px(0.))
                .overflow_y_scroll()
                .gap(px(space::ML))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(space::S))
                        .when_some(body.image, |this, image| {
                            this.child(img(image).size(px(32.)))
                        })
                        .children(body.icons.iter().map(|name| prompt_icon(c, name))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::XS))
                        .child(
                            TextRole::Label
                                .apply(div())
                                .text_color(p.text)
                                .child(body.title),
                        )
                        .when_some(body.message, |this, message| {
                            this.child(
                                TextRole::Supporting
                                    .apply(div())
                                    .text_color(p.text_secondary)
                                    .child(message),
                            )
                        }),
                )
                .children(body.detail),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .flex_none()
                .justify_end()
                .items_center()
                .gap(px(space::M))
                .mt(px(space::XL))
                .children(body.buttons),
        )
        .into_any_element()
}

pub fn pill(
    c: &Chrome,
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    primary: bool,
    on_click: Click,
) -> AnyElement {
    let id: SharedString = id.into();
    let selector = id.to_string();
    div()
        .debug_selector(move || selector)
        .child(
            PushButton::new(ElementId::Name(id), title, c.p)
                .kind(if primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Plain
                })
                .height(ardia_theme::tokens::pill_height::PROMPT)
                .on_click(move |event, window, cx| on_click(event, window, cx)),
        )
        .into_any_element()
}

pub fn prompt_popover(
    c: &Chrome,
    id: impl Into<ElementId>,
    width: f32,
    body: AnyElement,
    close: Option<Click>,
) -> crate::primitives::controls::PagePanel {
    let p = c.p;
    p.popover_panel(id, radius::card())
        .w(px(width))
        .relative()
        .text_color(p.text)
        .child(body)
        .when_some(close, |this, close| {
            this.child(
                div()
                    .absolute()
                    .top(px(PANEL_CLOSE_OFFSET))
                    .right(px(PANEL_CLOSE_OFFSET))
                    .child(
                        CloseButton::new("prompt-dismiss", p)
                            .on_click(move |event, window, cx| close(event, window, cx)),
                    ),
            )
        })
}

pub fn well(
    c: &Chrome,
    list: bool,
    gap: f32,
    fill: Option<Hsla>,
    children: Vec<AnyElement>,
) -> AnyElement {
    div()
        .rounded(px(radius::control()))
        .when(!list, |this| this.px(px(space::ML)))
        .py(px(if list { space::XS } else { space::M }))
        .flex()
        .flex_col()
        .gap(px(gap))
        .bg(fill.unwrap_or(c.p.group_fill))
        .children(children)
        .into_any_element()
}

pub fn check_row(
    c: &Chrome,
    id: impl Into<SharedString>,
    value: bool,
    label: impl Into<SharedString>,
    on_change: Change,
) -> AnyElement {
    let p = c.p;
    let id: SharedString = id.into();
    let label_selector = format!("{id}-label");
    let toggle = on_change.clone();
    let label: SharedString = label.into();
    crate::primitives::controls::Checkbox::row(ElementId::Name(id.clone()), label.clone(), value)
        .debug_selector(move || id.to_string())
        .flex_row()
        .items_start()
        .gap(px(space::M))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            toggle(!value, window, cx)
        })
        .child(
            Checkbox::new("check-row-box", value, "", p)
                .on_toggle(move |next, window, cx| on_change(next, window, cx)),
        )
        .child(
            div()
                .debug_selector(move || label_selector)
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(type_size::small()))
                .line_height(px(line_height::body()))
                .text_color(p.text)
                .child(label),
        )
        .into_any_element()
}

pub struct PanelRow {
    pub id: SharedString,
    pub icon: Option<&'static str>,
    pub leading: Option<AnyElement>,
    pub icon_color: Option<Hsla>,
    pub title: SharedString,
    pub accessible_name: Option<SharedString>,
    pub detail: Option<SharedString>,
    pub accessory: Vec<AnyElement>,
    pub on_click: Option<Click>,
    pub disabled: bool,
    pub destructive: bool,
    pub selected: Option<bool>,
    pub tooltip: Option<SharedString>,
    pub double_click: Option<Click>,
}

impl PanelRow {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        PanelRow {
            id: id.into(),
            icon: None,
            leading: None,
            icon_color: None,
            title: title.into(),
            accessible_name: None,
            detail: None,
            accessory: Vec::new(),
            on_click: None,
            disabled: false,
            destructive: false,
            selected: None,
            tooltip: None,
            double_click: None,
        }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn leading(mut self, leading: AnyElement) -> Self {
        self.leading = Some(leading);
        self
    }

    pub fn detail(mut self, detail: Option<impl Into<SharedString>>) -> Self {
        self.detail = detail.map(Into::into);
        self
    }

    pub fn accessible_name(mut self, name: impl Into<SharedString>) -> Self {
        self.accessible_name = Some(name.into());
        self
    }

    pub fn accessory(mut self, accessory: AnyElement) -> Self {
        self.accessory.push(accessory);
        self
    }

    pub fn on_click(mut self, click: Click) -> Self {
        self.on_click = Some(click);
        self
    }

    pub fn on_double_click(mut self, click: Click) -> Self {
        self.double_click = Some(click);
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn render(self, c: &Chrome) -> AnyElement {
        let p = *c.p;
        let tint = if self.destructive {
            p.destructive
        } else {
            p.text
        };
        let pressable = self.on_click.is_some() && !self.disabled;
        let selector = self.id.to_string();
        let leading = match (self.leading, self.icon) {
            (Some(leading), _) => Some(
                div()
                    .flex_none()
                    .size(px(panel::ICON_SLOT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(leading)
                    .into_any_element(),
            ),
            (None, Some(icon)) => Some(sym(
                c,
                icon,
                panel::ICON_SIZE,
                panel::ICON_SLOT,
                self.icon_color
                    .unwrap_or(if self.destructive { tint } else { p.icon }),
            )),
            (None, None) => None,
        };
        let double = self.double_click;
        let press_id = self.id.clone();
        let click = self.on_click.filter(|_| pressable);
        let row = ListRow::new(ElementId::Name(self.id), &p).interactive(pressable);
        let row = match self.selected {
            Some(selected) => row
                .label(self.accessible_name.unwrap_or_else(|| self.title.clone()))
                .selected(selected),
            None => row.when(pressable, |this| this.a11y_button(self.title.clone())),
        };
        row.debug_selector(move || selector)
            .min_h(px(panel::ROW_HEIGHT))
            .mx(px(panel::ROW_INSET))
            .padding(panel::ROW_PADDING, 0.)
            .gap(px(panel::ICON_GAP))
            .when(self.disabled, |this| this.opacity(UNAVAILABLE_OPACITY))
            .when(pressable, |this| this.cursor_pointer())
            .when_some(self.tooltip, |this, tip| this.tooltip(tooltip(tip, &p)))
            .when_some(click, |this, click| {
                this.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    if crate::click_chain::click(&format!("site-row:{press_id}"), event, window)
                        >= 2
                        && let Some(double) = double.as_ref()
                    {
                        double(event, window, cx);
                        return;
                    }
                    click(event, window, cx)
                })
            })
            .children(leading)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(space::S))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_size::body()))
                            .text_color(tint)
                            .child(self.title),
                    )
                    .when_some(self.detail, |this, detail| {
                        this.child(
                            div()
                                .line_clamp(2)
                                .text_size(px(type_size::caption()))
                                .text_color(p.text_secondary)
                                .child(detail),
                        )
                    }),
            )
            .children(self.accessory)
            .into_any_element()
    }
}

pub fn panel_separator(c: &Chrome) -> AnyElement {
    crate::primitives::controls::separator(c.p).into_any_element()
}

pub fn section_label(
    c: &Chrome,
    title: &'static str,
    top: f32,
    bottom: f32,
    accessory: Option<AnyElement>,
) -> AnyElement {
    crate::primitives::controls::section_label(title, c.p)
        .spacing(top, bottom)
        .when_some(accessory, |label, accessory| label.accessory(accessory))
        .into_any_element()
}

pub fn panel_header(
    c: &Chrome,
    icon: AnyElement,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
) -> AnyElement {
    let p = c.p;
    let text_height = line_height::body()
        + if subtitle.is_some() {
            line_height::caption()
        } else {
            0.0
        };
    let overhang = ((text_height - panel::ICON_SLOT) / 2.0).max(0.0);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(panel::ICON_GAP))
        .px(px(panel::INSET))
        .pt(px(panel::INSET - overhang))
        .pb(px(panel::HEADER_GAP))
        .child(
            div()
                .flex_none()
                .size(px(panel::ICON_SLOT))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    TextRole::Label
                        .apply(div())
                        .truncate()
                        .text_color(p.text)
                        .child(title.into()),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        TextRole::Caption
                            .apply(div())
                            .truncate()
                            .text_color(p.text_secondary)
                            .child(subtitle),
                    )
                }),
        )
        .into_any_element()
}

pub fn action_tile(
    c: &Chrome,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    active: bool,
    on_click: Click,
) -> AnyElement {
    div()
        .flex_1()
        .debug_selector(move || id.to_owned())
        .child(
            ActionTile::new(id, label, c.p)
                .outlined()
                .selected(active)
                .symbol(Arc::clone(c.host), icon)
                .on_click(move |event, window, cx| on_click(event, window, cx)),
        )
        .into_any_element()
}

pub struct ExtensionCell {
    pub id: SharedString,
    pub name: SharedString,
    pub icon: Option<Arc<Image>>,
    pub symbol: &'static str,
    pub dimmed: bool,
    pub menu: Option<crate::msg::MenuTarget>,
}

pub fn extension_tile(c: &Chrome, cell: ExtensionCell, on_click: Click) -> AnyElement {
    let ExtensionCell {
        id,
        name,
        icon,
        symbol: symbol_name,
        dimmed,
        menu: on_context,
    } = cell;
    let emit = c.emit.clone();
    let selector = id.to_string();
    let tile = ActionTile::new(ElementId::Name(id), name, c.p)
        .size(ActionTileSize::Compact)
        .on_click(move |event, window, cx| on_click(event, window, cx));
    let tile = match icon {
        Some(image) => tile.content(
            img(image)
                .size(px(18.))
                .when(dimmed, |i| i.opacity(UNAVAILABLE_OPACITY)),
        ),
        None => tile.symbol(Arc::clone(c.host), symbol_name),
    };
    let tile = match on_context {
        Some(target) => tile.on_context_menu(move |event, window, cx| {
            emit.send(
                crate::msg::Msg::Menu(Some((target.clone(), event.position()))),
                window,
                cx,
            );
        }),
        None => tile,
    };
    div()
        .flex_1()
        .debug_selector(move || selector)
        .child(tile)
        .into_any_element()
}

pub fn grid_columns(action_count: usize) -> usize {
    if action_count == 3 { 3 } else { 4 }
}

pub fn tile_row(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .gap(px(SITE_GAP))
        .px(px(panel::INSET))
        .children(children)
        .into_any_element()
}

pub fn tile_grid(columns: usize, cells: Vec<AnyElement>) -> AnyElement {
    let columns = columns.max(1);
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let row: Vec<AnyElement> = cells.by_ref().take(columns).collect();
        let spacers = columns - row.len();
        rows.push(
            div()
                .flex()
                .flex_row()
                .gap(px(SITE_GAP))
                .children(row)
                .children((0..spacers).map(|_| div().flex_1()))
                .into_any_element(),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(SITE_GAP))
        .px(px(panel::INSET))
        .children(rows)
        .into_any_element()
}

pub fn setting_row(
    c: &Chrome,
    id: impl Into<SharedString>,
    icon: &'static str,
    title: impl Into<SharedString>,
    value: impl Into<SharedString>,
    on: bool,
    on_click: Option<Click>,
) -> AnyElement {
    let p = *c.p;
    let id: SharedString = id.into();
    let selector = id.to_string();
    let title: SharedString = title.into();
    let value: SharedString = value.into();
    let row = ListRow::new(ElementId::Name(id), &p).interactive(on_click.is_some());
    let row = match on_click {
        Some(click) => row
            .a11y_button(format!("{title}: {value}"))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                click(event, window, cx)
            })
            .cursor_pointer(),
        None => row.cursor_default(),
    };
    row.debug_selector(move || selector)
        .height(SETTING_HEIGHT)
        .mx(px(panel::ROW_INSET))
        .padding(panel::ROW_PADDING, 0.)
        .gap(px(panel::ICON_GAP))
        .child(
            IconTile::holding(
                sym_weight(
                    c,
                    icon,
                    12.,
                    18.,
                    SymbolWeight::Medium,
                    if on { p.on_accent } else { p.icon },
                ),
                &p,
            )
            .round()
            .fill(if on { p.accent } else { p.prompt_fill }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    TextRole::BodyEmphasis
                        .apply(div())
                        .truncate()
                        .text_color(p.text)
                        .child(title),
                )
                .child(
                    TextRole::Caption
                        .apply(div())
                        .truncate()
                        .text_color(p.text_secondary)
                        .child(value),
                ),
        )
        .into_any_element()
}

pub struct Chip {
    pub id: &'static str,
    pub icon: &'static str,
    pub title: SharedString,
    pub color: Option<Hsla>,
    pub open: bool,
    pub tooltip: Option<SharedString>,
}

pub fn chip_button(c: &Chrome, chip: Chip, on_click: Option<Click>) -> AnyElement {
    let id = chip.id;
    div()
        .debug_selector(move || id.to_owned())
        .child(
            ActionTile::new(id, chip.title, c.p)
                .inline()
                .size(ActionTileSize::Compact)
                .open(chip.open)
                .ink(chip.color)
                .tooltip(chip.tooltip)
                .symbol(Arc::clone(c.host), chip.icon)
                .map(|tile| match on_click {
                    Some(click) => tile.on_click(move |event, window, cx| click(event, window, cx)),
                    None => tile,
                }),
        )
        .into_any_element()
}

pub fn more_button(c: &Chrome, on_click: Click) -> AnyElement {
    let label = "More Site Controls";
    div()
        .debug_selector(|| "site-more".into())
        .child(
            IconButton::new("site-more", Icon::Ellipsis, c.p)
                .symbol(Arc::clone(c.host), "ellipsis")
                .square(FOOTER_CONTROL, ardia_theme::tokens::capsule(FOOTER_CONTROL))
                .glyph(12.)
                .weight(SymbolWeight::Semibold)
                .washed(c.p)
                .label(label)
                .tooltip(label, c.p)
                .on_click(move |event, window, cx| on_click(event, window, cx)),
        )
        .into_any_element()
}

pub fn click(f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Click {
    Rc::new(f)
}

pub fn emit_click(c: &Chrome, msgs: Vec<crate::msg::Msg>) -> Click {
    let emit = c.emit.clone();
    Rc::new(move |_, window, cx| {
        for msg in msgs.iter().cloned() {
            emit.send(msg, window, cx);
        }
    })
}
