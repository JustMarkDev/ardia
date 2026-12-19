use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ardia_shell::canvas_input::{canvas_listeners, canvas_pointer};
pub use ardia_shell::scroll_view::ScrollViewWidget;
use ardia_shell::{
    CompiledStyle, NativeWidget, NativeWidgetRegistry, WidgetContext, WidgetEmitter,
};
use ardia_state::docks::DockEdge;
use gpui::{
    AnyElement, App, Bounds, Entity, FontWeight, Hsla, MouseButton, PathBuilder, Pixels, Point,
    SharedString, Subscription, Window, div, point, prelude::*, px, size,
};
use serde_json::json;

use crate::chrome_slots::{SlotId, native_slot};
use crate::plugins::markdown::{Block, Span, parse_markdown};
use crate::primitives::controls::{ButtonKind, PushButton, field_metrics};
use crate::primitives::icons::{Icon, icon, symbol_icon};
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::tokens::{SheetSize, space};
use crate::primitives::virtual_list::{self, VirtualItem};
use crate::sidebar::motion_clock;
use ardia_theme::tokens::{concentric, radius};
pub use thumbnail::TabViewportWidget;

mod card_faces;
mod group_faces;
mod tab_faces;
mod thumbnail;

pub const MAX_MARKDOWN_BYTES: usize = 256 * 1024;
pub const MAX_LIST_ITEMS: usize = 100_000;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

pub const MAX_WEBVIEW_URL_BYTES: usize = 8 * 1024;
pub const MAX_WEBVIEW_ORIGINS: usize = 64;

pub type WebViewProvider =
    Rc<dyn Fn(&str, Option<&str>, &mut Window, &mut App) -> Option<AnyElement>>;

thread_local! {
    static WEBVIEWS: RefCell<Option<WebViewProvider>> = const { RefCell::new(None) };
}

pub fn set_webview_provider(provider: Option<WebViewProvider>) {
    let guarded = provider.map(|provider| -> WebViewProvider {
        Rc::new(move |id, url, window, app| {
            if url.is_some_and(|url| !safe_webview_url(url)) {
                ardia_telemetry::counts::count("shell_webview_urls_refused");
                return None;
            }
            provider(id, url, window, app)
        })
    });
    WEBVIEWS.with_borrow_mut(|slot| *slot = guarded);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebOrigin {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
}

fn split_url(url: &str) -> Option<(String, &str)> {
    if url.len() > MAX_WEBVIEW_URL_BYTES || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (scheme, rest) = url.split_once(':')?;
    if scheme.is_empty()
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), rest))
}

pub fn web_origin(url: &str) -> Option<WebOrigin> {
    let (scheme, rest) = split_url(url)?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.strip_prefix("//")?;
    let end = authority.find(['/', '?', '#']).unwrap_or(authority.len());
    let authority = &authority[..end];
    if authority.is_empty() || authority.contains(['@', '\\', '%']) {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (inside, after) = bracketed.split_once(']')?;
            let port = match after {
                "" => None,
                tail => Some(tail.strip_prefix(':')?.parse::<u16>().ok()?),
            };
            (&authority[..inside.len() + 2], port)
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port.parse::<u16>().ok()?)),
            None => (authority, None),
        },
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':' | '_'))
    {
        return None;
    }
    Some(WebOrigin { scheme, host, port })
}

pub fn safe_webview_url(url: &str) -> bool {
    match split_url(url) {
        Some((scheme, rest)) => match scheme.as_str() {
            "http" | "https" => web_origin(url).is_some(),
            "about" => rest == "blank",
            _ => false,
        },
        None => false,
    }
}

fn origin_pattern(pattern: &str) -> Option<(String, String, Option<u16>, bool)> {
    let wildcard = pattern.contains("://*.");
    let concrete = pattern.replacen("://*.", "://", 1);
    let origin = web_origin(&concrete)?;
    let path = concrete.splitn(4, '/').nth(3).unwrap_or("");
    if !path.is_empty() {
        return None;
    }
    Some((origin.scheme, origin.host, origin.port, wildcard))
}

pub fn valid_origin_pattern(pattern: &str) -> bool {
    origin_pattern(pattern).is_some()
}

pub fn webview_url_allowed(url: &str, origins: &[String]) -> bool {
    if !safe_webview_url(url) {
        return false;
    }
    let Some(origin) = web_origin(url) else {
        return url == "about:blank";
    };
    origins.iter().take(MAX_WEBVIEW_ORIGINS).any(|pattern| {
        let Some((scheme, host, port, wildcard)) = origin_pattern(pattern) else {
            return false;
        };
        let host_matches = if wildcard {
            origin
                .host
                .strip_suffix(host.as_str())
                .is_some_and(|prefix| prefix.ends_with('.') && prefix.len() > 1)
        } else {
            origin.host == host
        };
        scheme == origin.scheme && host_matches && port == origin.port
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WidgetPolicy {
    pub tab_viewport: bool,
    pub webview_origins: Vec<String>,
}

fn color(cx: &WidgetContext<'_>, name: &str) -> Hsla {
    cx.palette.get(name).unwrap_or_else(gpui::transparent_black)
}

fn styled<E: Styled>(mut element: E, style: Option<&CompiledStyle>) -> E {
    if let Some(style) = style {
        element.style().refine(&style.base);
    }
    element
}

fn slot_style(style: Option<&CompiledStyle>) -> gpui::StyleRefinement {
    let mut base = gpui::StyleRefinement::default();
    base.size.width = Some(gpui::relative(1.0).into());
    base.size.height = Some(gpui::relative(1.0).into());
    if let Some(style) = style {
        base.refine(&style.base);
    }
    base
}

fn finite(value: Option<f64>, low: f32, high: f32, fallback: f32) -> f32 {
    value.map_or(fallback, |value| (value as f32).clamp(low, high))
}

pub struct NativeSlotWidget;

impl NativeWidget for NativeSlotWidget {
    fn props_type(&self) -> &str {
        "{ name?: string }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Embeds an Ardia chrome slot by name, or with no name the default element a wrap or replace contribution received.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        let name = cx
            .prop_str("name")
            .filter(|name| !name.is_empty() && name.len() <= 128)
            .map(|name| SharedString::from(name.to_owned()));
        native_slot(name)
            .styled(slot_style(cx.style))
            .into_any_element()
    }
}

struct SlotContent(SlotId);

impl NativeWidget for SlotContent {
    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        native_slot(Some(self.0.as_str().into()))
            .styled(slot_style(cx.style))
            .into_any_element()
    }
}

pub struct DockAreaWidget;

impl NativeWidget for DockAreaWidget {
    fn props_type(&self) -> &str {
        "{ edge: \"left\" | \"right\" | \"top\" | \"bottom\" }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Places one of the window's dock rails, with its panel tabs and splitter, inside a replaced window.root.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        match cx.prop_str("edge").and_then(DockEdge::parse) {
            Some(edge) => native_slot(Some(SlotId::dock(edge).as_str().into()))
                .styled(slot_style(cx.style))
                .into_any_element(),
            None => styled(div(), cx.style).into_any_element(),
        }
    }
}

pub struct LiquidGlassWidget;

impl NativeWidget for LiquidGlassWidget {
    fn props_type(&self) -> &str {
        "{ radius?: number; tint?: number }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "A translucent glass surface that fills its parent; put it first so content draws above it.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let radius = finite(cx.prop_f64("radius"), 0.0, 64.0, 12.0);
        let tint = finite(
            cx.prop_f64("tint"),
            0.0,
            1.0,
            crate::primitives::glass::GlassRole::Popover.opacity(),
        );
        let surface = color(&cx, "surface");
        let channels = gpui::Rgba::from(surface);
        let permitted = crate::look::glass_permitted();
        let fill = ardia_theme::RgbaColor::new(
            channels.r,
            channels.g,
            channels.b,
            if permitted { tint } else { 1. },
        );
        let glass = crate::primitives::glass::widget_glass(
            fill,
            surface.l < 0.5,
            radius,
            window.liquid_glass_available() && permitted,
        );
        styled(glass.debug_selector(|| "liquid-glass".to_owned()), cx.style).into_any_element()
    }
}

#[derive(Default)]
struct EchoGuard {
    sent: u64,
    answered: u64,
    last_value: Option<String>,
}

impl EchoGuard {
    fn posted(&mut self, seq: u64) {
        self.sent = self.sent.max(seq);
    }

    fn resolve(
        &mut self,
        value: Option<&str>,
        seen: u64,
        text: &str,
        focused: bool,
    ) -> Option<String> {
        let value = value?;
        if seen < self.sent {
            return None;
        }
        let answer = self.answered < self.sent;
        self.answered = self.sent;
        let changed = self.last_value.as_deref() != Some(value);
        self.last_value = Some(value.to_owned());
        (value != text && (answer || changed || !focused)).then(|| value.to_owned())
    }
}

struct ShellInput {
    input: Entity<TextInput>,
    placeholder: SharedString,
    echoes: EchoGuard,
    emitter: Option<WidgetEmitter>,
    _events: Subscription,
}

impl ShellInput {
    fn new(placeholder: SharedString, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(placeholder.clone(), cx);
            input.set_verbatim_placeholder(true);
            input
        });
        let events = cx.subscribe(
            &input,
            |shell: &mut ShellInput, input, event: &InputEvent, cx| {
                let name = match event {
                    InputEvent::Changed { .. } => "change",
                    InputEvent::Submit(_) => "submit",
                    _ => return,
                };
                let text = clip(input.read(cx).text(), MAX_INPUT_BYTES);
                if let Some(seq) = shell
                    .emitter
                    .as_ref()
                    .and_then(|emitter| emitter.emit_seq(name, &json!(text)))
                {
                    shell.echoes.posted(seq);
                }
            },
        );
        ShellInput {
            input,
            placeholder,
            echoes: EchoGuard::default(),
            emitter: None,
            _events: events,
        }
    }
}

fn clip(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub struct TextInputWidget;

impl NativeWidget for TextInputWidget {
    fn props_type(&self) -> &str {
        "{ value?: string; placeholder?: string }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("change", "string"), ("submit", "string")]
    }

    fn doc(&self) -> Option<&str> {
        Some("Ardia's native single-line text field with IME, undo and selection.")
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let placeholder =
            SharedString::from(clip(cx.prop_str("placeholder").unwrap_or(""), 512).to_owned());
        let value = cx
            .prop_str("value")
            .map(|value| clip(value, MAX_INPUT_BYTES).to_owned());
        let state = {
            let placeholder = placeholder.clone();
            window.use_keyed_state(cx.id.clone(), app, move |_, cx| {
                ShellInput::new(placeholder, cx)
            })
        };
        let emitter = cx.emitter.clone();
        let seen = emitter.event_seq();
        let input = state.read(app).input.clone();
        let focused = input.read(app).is_focused(window);
        let current = input.read(app).text().to_owned();
        let (stale, apply) = state.update(app, |shell, _| {
            shell.emitter = Some(emitter);
            let stale = shell.placeholder != placeholder;
            shell.placeholder = placeholder.clone();
            let apply = shell
                .echoes
                .resolve(value.as_deref(), seen, &current, focused);
            (stale, apply)
        });
        input.update(app, |input, icx| {
            if stale {
                input.set_placeholder(placeholder.clone(), icx);
            }
            input.set_style(
                InputStyle {
                    text: color(&cx, "foreground"),
                    placeholder: color(&cx, "muted"),
                    caret: color(&cx, "accent"),
                    selection: cx
                        .palette
                        .get("selection")
                        .unwrap_or_else(|| color(&cx, "surface-hover")),
                    ..InputStyle::default()
                },
                icx,
            );
            if let Some(value) = apply {
                input.set_text(value, false, icx);
            }
        });
        styled(
            div()
                .debug_selector(|| "shell-text-input".to_owned())
                .flex()
                .items_center()
                .h(px(field_metrics::TEXT_HEIGHT))
                .px(px(space::M))
                .rounded(px(concentric(radius::field(), space::XXS)))
                .border_1()
                .border_color(color(&cx, "border")),
            cx.style,
        )
        .child(input)
        .into_any_element()
    }
}

pub struct VirtualListWidget;

struct ListMemory {
    key: SharedString,
}

impl Drop for ListMemory {
    fn drop(&mut self) {
        virtual_list::forget(&self.key);
    }
}

impl NativeWidget for VirtualListWidget {
    fn props_type(&self) -> &str {
        "{ items: string[]; rowHeight?: number; selected?: number }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("select", "number")]
    }

    fn doc(&self) -> Option<&str> {
        Some("A virtualised list that only lays out the rows in view, for up to 100,000 items.")
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let items: Arc<Vec<SharedString>> = Arc::new(
            cx.props
                .get("items")
                .and_then(|items| items.as_array())
                .map(|items| {
                    items
                        .iter()
                        .take(MAX_LIST_ITEMS)
                        .map(|item| match item {
                            serde_json::Value::String(text) => {
                                SharedString::from(clip(text, 1024).to_owned())
                            }
                            other => SharedString::from(clip(&other.to_string(), 1024).to_owned()),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        );
        let row = finite(cx.prop_f64("rowHeight"), 12.0, 400.0, 28.0);
        let selected = cx
            .prop_f64("selected")
            .filter(|value| *value >= 0.0)
            .map(|value| value as usize);
        let text = color(&cx, "foreground");
        let hover = color(&cx, "surface-hover");
        let chosen = cx.palette.get("selected").unwrap_or(hover);
        let emitter = cx.emitter.clone();
        let revision = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            items.hash(&mut hasher);
            row.to_bits().hash(&mut hasher);
            hasher.finish()
        };
        let key = window
            .use_keyed_state(cx.id.clone(), app, |_, cx| ListMemory {
                key: SharedString::from(format!("shell-list:{}", cx.entity_id())),
            })
            .read(app)
            .key
            .clone();
        let handle = virtual_list::scroll_handle(key.clone());
        let list = virtual_list::virtual_list(key.clone(), &handle)
            .items_with(revision, items.len(), |index| {
                VirtualItem::new(SharedString::from(index.to_string()), row)
            })
            .render(|index, _| {
                let emitter = emitter.clone();
                crate::primitives::list::ListRow::compact_option(
                    index,
                    items[index].clone(),
                    selected == Some(index),
                    chosen,
                    hover,
                    text,
                )
                .h(px(row))
                .on_click(move |_, _, _| {
                    emitter.emit("select", &json!(index));
                })
                .into_any_element()
            });
        styled(
            div()
                .id(key)
                .debug_selector(|| "shell-virtual-list".to_owned())
                .overflow_y_scroll()
                .track_scroll(&handle),
            cx.style,
        )
        .child(list)
        .into_any_element()
    }
}

pub struct MarkdownWidget;

fn spans_text(spans: &[Span]) -> SharedString {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
    }
    SharedString::from(out)
}

pub(crate) fn markdown_heading_size(level: u8) -> f32 {
    use crate::primitives::tokens::type_size;
    match level {
        1 => type_size::display(),
        2 => type_size::large(),
        3 => type_size::title(),
        _ => type_size::body(),
    }
}

fn block(block: &Block, text: Hsla, muted: Hsla, code: Hsla, depth: usize) -> AnyElement {
    match block {
        Block::Heading { level, spans } => div()
            .text_size(px(markdown_heading_size(*level)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .child(spans_text(spans))
            .into_any_element(),
        Block::Paragraph(spans) => div()
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .text_color(text)
            .child(spans_text(spans))
            .into_any_element(),
        Block::Code { text: body, .. } => div()
            .p(px(space::M))
            .rounded(px(concentric(radius::control(), 2.0)))
            .bg(code)
            .text_size(px(crate::primitives::tokens::type_size::small()))
            .font_family(crate::look::mono_font())
            .text_color(text)
            .child(SharedString::from(body.clone()))
            .into_any_element(),
        Block::List { ordered, items } => div()
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .children(items.iter().enumerate().map(|(index, item)| {
                let marker = if *ordered {
                    format!("{}.", index + 1)
                } else {
                    item.marker.clone()
                };
                div()
                    .flex()
                    .gap(px(space::S))
                    .pl(px(12.0 * item.depth as f32))
                    .text_size(px(crate::primitives::tokens::type_size::body()))
                    .text_color(text)
                    .child(div().text_color(muted).child(SharedString::from(marker)))
                    .child(spans_text(&item.spans))
            }))
            .into_any_element(),
        Block::Quote(blocks) if depth < 4 => div()
            .pl(px(space::ML))
            .border_l_2()
            .border_color(muted)
            .flex()
            .flex_col()
            .gap(px(space::S))
            .children(
                blocks
                    .iter()
                    .map(|inner| self::block(inner, text, muted, code, depth + 1)),
            )
            .into_any_element(),
        Block::Quote(_) => div().into_any_element(),
        Block::Rule => div().h(px(1.0)).bg(muted).into_any_element(),
    }
}

impl NativeWidget for MarkdownWidget {
    fn props_type(&self) -> &str {
        "{ source: string }"
    }

    fn doc(&self) -> Option<&str> {
        Some("Renders markdown with Ardia's markdown parser.")
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        let source = clip(cx.prop_str("source").unwrap_or(""), MAX_MARKDOWN_BYTES);
        let text = color(&cx, "foreground");
        let muted = color(&cx, "muted");
        let code = color(&cx, "surface-hover");
        let blocks = parse_markdown(source);
        styled(
            div()
                .debug_selector(|| "shell-markdown".to_owned())
                .flex()
                .flex_col()
                .gap(px(space::M)),
            cx.style,
        )
        .children(blocks.iter().map(|item| block(item, text, muted, code, 0)))
        .into_any_element()
    }
}

pub struct WebViewWidget {
    pub origins: Option<Arc<[String]>>,
}

impl NativeWidget for WebViewWidget {
    fn props_type(&self) -> &str {
        "{ id: string; url?: string }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Hosts a plugin web view supplied by the plugin runtime; it stays empty until one is attached.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let id = cx
            .prop_str("id")
            .filter(|id| !id.is_empty() && id.len() <= 128);
        let url = cx.prop_str("url");
        let permitted = match (&self.origins, url) {
            (_, Some(url)) if !safe_webview_url(url) => false,
            (Some(origins), Some(url)) => webview_url_allowed(url, origins),
            (Some(_), None) => false,
            (None, _) => true,
        };
        if !permitted {
            ardia_telemetry::counts::count("shell_webview_urls_refused");
        }
        let provided = id.filter(|_| permitted).and_then(|id| {
            let provider = WEBVIEWS.with_borrow(Clone::clone)?;
            provider(id, url, window, app)
        });
        styled(
            div()
                .debug_selector(|| "shell-webview".to_owned())
                .relative(),
            cx.style,
        )
        .children(provided)
        .into_any_element()
    }
}

pub struct IconWidget;

fn named_icon(name: &str) -> Option<Icon> {
    static NAMES: std::sync::LazyLock<std::collections::HashMap<String, Icon>> =
        std::sync::LazyLock::new(|| {
            Icon::ALL
                .iter()
                .map(|icon| (format!("{icon:?}"), *icon))
                .collect()
        });
    NAMES.get(name).copied()
}

impl NativeWidget for IconWidget {
    fn props_type(&self) -> &str {
        "{ name: string; size?: number; color?: string }"
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        let name = cx.prop_str("name").unwrap_or_default().trim();
        let side = finite(cx.prop_f64("size"), 8.0, 64.0, 14.0);
        let ink =
            color_field(cx.props, "color", cx.palette).unwrap_or_else(|| color(&cx, "foreground"));
        let glyph = if let Some(variant) = named_icon(name) {
            icon(variant, side, ink)
        } else if !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        {
            symbol_icon(name.to_owned(), Icon::QuestionCircle, side, ink)
        } else {
            icon(Icon::QuestionCircle, side, ink)
        };
        styled(
            div()
                .debug_selector(|| "shell-icon".to_owned())
                .size(crate::scale::px(side))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(glyph),
            cx.style,
        )
        .into_any_element()
    }
}

pub const MAX_CANVAS_COMMANDS: usize = 16_384;
pub const MAX_CANVAS_POINTS: usize = 2048;

fn parse_canvas_color(raw: &str, palette: &ardia_shell::ThemePalette) -> Option<Hsla> {
    let trimmed = raw.trim();
    if let Some(token) = palette.get(trimmed) {
        return Some(token);
    }
    let hex = trimmed.strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (r, g, b, a) = match hex.len() {
        6 => (
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            255u8,
        ),
        8 => (
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            u8::from_str_radix(&hex[6..8], 16).ok()?,
        ),
        3 => {
            let expand = |s: &str| u8::from_str_radix(s, 16).ok().map(|v| v * 17);
            (
                expand(&hex[0..1])?,
                expand(&hex[1..2])?,
                expand(&hex[2..3])?,
                255u8,
            )
        }
        _ => return None,
    };
    Some(
        gpui::Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
        .into(),
    )
}

#[derive(Clone, Debug)]
enum DrawOp {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<Hsla>,
        stroke: Option<Hsla>,
        width: f32,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke: Hsla,
        width: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        fill: Option<Hsla>,
        stroke: Option<Hsla>,
        width: f32,
        closed: bool,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        fill: Option<Hsla>,
        stroke: Option<Hsla>,
        width: f32,
    },
}

const MAX_COORD: f64 = 1_000_000.0;

fn bounded_f32(value: Option<f64>, low: f64, high: f64) -> Option<f32> {
    let clamped = value?.clamp(low, high) as f32;
    clamped.is_finite().then_some(clamped)
}

fn num_field(value: &serde_json::Value, key: &str, default: f32) -> f32 {
    bounded_f32(
        value
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .filter(|n| n.is_finite()),
        -MAX_COORD,
        MAX_COORD,
    )
    .unwrap_or(default)
}

fn color_field(
    value: &serde_json::Value,
    key: &str,
    palette: &ardia_shell::ThemePalette,
) -> Option<Hsla> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .and_then(|raw| parse_canvas_color(raw, palette))
}

fn parse_draw_ops(
    value: Option<&serde_json::Value>,
    palette: &ardia_shell::ThemePalette,
) -> Vec<DrawOp> {
    let Some(items) = value.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len().min(MAX_CANVAS_COMMANDS));
    for item in items.iter().take(MAX_CANVAS_COMMANDS) {
        let Some(kind) = item.get("type").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let width = num_field(item, "width", 1.0).clamp(0.5, 64.0);
        match kind {
            "rect" | "roundedRect" => {
                let w = num_field(item, "w", 0.0).max(0.0);
                let h = num_field(item, "h", 0.0).max(0.0);
                let fill = color_field(item, "fill", palette);
                let stroke = color_field(item, "stroke", palette);
                if w > 0.0 && h > 0.0 && (fill.is_some() || stroke.is_some()) {
                    out.push(DrawOp::Rect {
                        x: num_field(item, "x", 0.0),
                        y: num_field(item, "y", 0.0),
                        w,
                        h,
                        radius: num_field(item, "radius", num_field(item, "r", 0.0))
                            .clamp(0.0, w.min(h) / 2.0),
                        fill,
                        stroke,
                        width,
                    });
                }
            }
            "line" => {
                if let Some(stroke) = color_field(item, "stroke", palette) {
                    out.push(DrawOp::Line {
                        x1: num_field(item, "x1", 0.0),
                        y1: num_field(item, "y1", 0.0),
                        x2: num_field(item, "x2", 0.0),
                        y2: num_field(item, "y2", 0.0),
                        stroke,
                        width,
                    });
                }
            }
            "polyline" | "polygon" => {
                let Some(raw_points) = item.get("points").and_then(serde_json::Value::as_array)
                else {
                    continue;
                };
                let points: Vec<(f32, f32)> = raw_points
                    .iter()
                    .take(MAX_CANVAS_POINTS)
                    .filter_map(|pt| {
                        let pair = pt.as_array()?;
                        let x = bounded_f32(
                            pair.first()?.as_f64().filter(|n| n.is_finite()),
                            -MAX_COORD,
                            MAX_COORD,
                        )?;
                        let y = bounded_f32(
                            pair.get(1)?.as_f64().filter(|n| n.is_finite()),
                            -MAX_COORD,
                            MAX_COORD,
                        )?;
                        Some((x, y))
                    })
                    .collect();
                let fill = color_field(item, "fill", palette);
                let stroke = color_field(item, "stroke", palette);
                if points.len() >= 2 && (fill.is_some() || stroke.is_some()) {
                    out.push(DrawOp::Polyline {
                        points,
                        fill,
                        stroke,
                        width,
                        closed: kind == "polygon"
                            || item
                                .get("closed")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                    });
                }
            }
            "circle" => {
                let r = num_field(item, "r", 0.0).max(0.0);
                let fill = color_field(item, "fill", palette);
                let stroke = color_field(item, "stroke", palette);
                if r > 0.0 && (fill.is_some() || stroke.is_some()) {
                    out.push(DrawOp::Circle {
                        cx: num_field(item, "cx", num_field(item, "x", 0.0)),
                        cy: num_field(item, "cy", num_field(item, "y", 0.0)),
                        r,
                        fill,
                        stroke,
                        width,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn paint_draw_op(op: &DrawOp, origin: Point<Pixels>, window: &mut Window) {
    match op {
        DrawOp::Rect {
            x,
            y,
            w,
            h,
            radius,
            fill,
            stroke,
            width,
        } => {
            let bounds = Bounds::new(
                point(origin.x + px(*x), origin.y + px(*y)),
                size(px(*w), px(*h)),
            );
            let mut quad = gpui::PaintQuad {
                bounds,
                corner_radii: gpui::Corners::all(px(*radius)),
                background: fill.unwrap_or_else(gpui::transparent_black).into(),
                border_widths: if stroke.is_some() {
                    gpui::Edges::all(px(*width))
                } else {
                    gpui::Edges::default()
                },
                border_color: stroke.unwrap_or_else(gpui::transparent_black),
                border_style: gpui::BorderStyle::Solid,
            };
            if fill.is_none() {
                quad.background = gpui::transparent_black().into();
            }
            window.paint_quad(quad);
        }
        DrawOp::Line {
            x1,
            y1,
            x2,
            y2,
            stroke,
            width,
        } => {
            let mut builder = PathBuilder::stroke(px(*width));
            builder.move_to(point(origin.x + px(*x1), origin.y + px(*y1)));
            builder.line_to(point(origin.x + px(*x2), origin.y + px(*y2)));
            if let Ok(path) = builder.build() {
                window.paint_path(path, *stroke);
            }
        }
        DrawOp::Polyline {
            points,
            fill,
            stroke,
            width,
            closed,
        } => {
            if let Some(fill) = fill {
                let mut builder = PathBuilder::fill();
                builder.move_to(point(
                    origin.x + px(points[0].0),
                    origin.y + px(points[0].1),
                ));
                for &(x, y) in &points[1..] {
                    builder.line_to(point(origin.x + px(x), origin.y + px(y)));
                }
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, *fill);
                }
            }
            if let Some(stroke) = stroke {
                let mut builder = PathBuilder::stroke(px(*width));
                builder.move_to(point(
                    origin.x + px(points[0].0),
                    origin.y + px(points[0].1),
                ));
                for &(x, y) in &points[1..] {
                    builder.line_to(point(origin.x + px(x), origin.y + px(y)));
                }
                if *closed {
                    builder.close();
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, *stroke);
                }
            }
        }
        DrawOp::Circle {
            cx,
            cy,
            r,
            fill,
            stroke,
            width,
        } => {
            let bounds = Bounds::new(
                point(origin.x + px(*cx - *r), origin.y + px(*cy - *r)),
                size(px(*r * 2.0), px(*r * 2.0)),
            );
            window.paint_quad(gpui::PaintQuad {
                bounds,
                corner_radii: gpui::Corners::all(px(*r)),
                background: fill.unwrap_or_else(gpui::transparent_black).into(),
                border_widths: if stroke.is_some() {
                    gpui::Edges::all(px(*width))
                } else {
                    gpui::Edges::default()
                },
                border_color: stroke.unwrap_or_else(gpui::transparent_black),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }
}

pub struct CanvasWidget;

impl NativeWidget for CanvasWidget {
    fn props_type(&self) -> &str {
        "{ commands?: Array<{ type: \"rect\" | \"roundedRect\" | \"line\" | \"polyline\" | \"polygon\" | \"circle\"; x?: number; y?: number; w?: number; h?: number; cx?: number; cy?: number; r?: number; radius?: number; x1?: number; y1?: number; x2?: number; y2?: number; points?: [number, number][]; fill?: string; stroke?: string; width?: number; closed?: boolean }> }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[
            ("click", "CanvasPointerPayload"),
            ("pointerDown", "CanvasPointerPayload"),
            ("pointerMove", "CanvasPointerPayload"),
            ("pointerUp", "CanvasPointerPayload"),
        ]
    }

    fn doc(&self) -> Option<&str> {
        Some("Draws vector primitives directly in GPUI with local pointer coordinates.")
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let ops = parse_draw_ops(cx.props.get("commands"), cx.palette);
        let emitter = cx.emitter;
        let pointer = ["pointerDown", "pointerMove", "pointerUp"]
            .iter()
            .any(|name| emitter.listens(name));
        let drag = (pointer || emitter.listens("click"))
            .then(|| window.use_keyed_state(cx.id.clone(), app, |_, _| Cell::new(None)));
        let click_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let paint_bounds = click_bounds.clone();
        let mut root = styled(
            div()
                .id(cx.id)
                .debug_selector(|| "shell-canvas".to_owned())
                .relative()
                .overflow_hidden(),
            cx.style,
        );
        if emitter.listens("click")
            && let Some(state) = &drag
        {
            let emitter = emitter.clone();
            let name = format!("shell-canvas:{}", state.entity_id());
            let click = move |event: &gpui::ClickEvent, window: &mut Window, _: &mut App| {
                let button = match event {
                    gpui::ClickEvent::Mouse(mouse) => mouse.down.button,
                    _ => MouseButton::Left,
                };
                if matches!(button, MouseButton::Navigate(_)) {
                    return;
                }
                let count = crate::click_chain::click(&name, event, window);
                emitter.emit(
                    "click",
                    &canvas_pointer(
                        click_bounds.get(),
                        event.position(),
                        button,
                        count,
                        event.modifiers(),
                        false,
                    ),
                );
            };
            root = root.on_click(click.clone()).on_aux_click(click);
        }
        let layer = gpui::canvas(
            move |bounds, window, _| {
                paint_bounds.set(bounds);
                pointer.then(|| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
            },
            move |bounds, hitbox, window, _| {
                for op in &ops {
                    paint_draw_op(op, bounds.origin, window);
                }
                if let (Some(hitbox), Some(drag)) = (hitbox, drag) {
                    canvas_listeners(
                        window,
                        hitbox,
                        bounds,
                        emitter,
                        drag,
                        crate::click_chain::down,
                    );
                }
            },
        )
        .size_full();
        root.child(layer).into_any_element()
    }
}

pub struct FaviconWidget;

impl NativeWidget for FaviconWidget {
    fn props_type(&self) -> &str {
        "{ url?: string; favicon?: string; icon?: string; title?: string; size?: number }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Renders a site favicon, custom icon, or letter tile with Ardia's native favicon renderer.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let url = cx.prop_str("url").unwrap_or("");
        let favicon = cx.prop_str("favicon");
        let icon = cx.prop_str("icon");
        let title = cx.prop_str("title").unwrap_or("");
        let side = finite(cx.prop_f64("size"), 8.0, 128.0, 16.0);
        let palette = crate::alert::default_palette(window.appearance());
        let resolved = crate::primitives::favicon::favicon_of(url, favicon, icon, title);
        let rendered = favicon_element(&resolved, side, &palette, cx.image_loader);
        styled(
            div()
                .debug_selector(|| "shell-favicon".to_owned())
                .flex()
                .items_center()
                .justify_center()
                .child(rendered),
            cx.style,
        )
        .into_any_element()
    }
}

fn favicon_element(
    resolved: &crate::primitives::favicon::Favicon,
    side: f32,
    palette: &crate::look::Palette,
    loader: Option<&ardia_shell::ImageLoader>,
) -> AnyElement {
    let remote = match (resolved, loader) {
        (crate::primitives::favicon::Favicon::Remote { url, .. }, Some(loader)) => loader(
            ardia_shell::ImageKind::Uri(gpui::SharedUri::from(url.clone())),
        ),
        _ => None,
    };
    match remote {
        Some(source) => {
            let fallback = resolved.clone();
            let palette = *palette;
            gpui::img(source)
                .size(px(side))
                .rounded(px((side * 0.2).clamp(2.0, 4.0)))
                .object_fit(gpui::ObjectFit::Contain)
                .with_fallback(move || {
                    crate::primitives::favicon::render_favicon(&fallback, side, &palette)
                })
                .into_any_element()
        }
        None => crate::primitives::favicon::render_favicon(resolved, side, palette),
    }
}

pub struct ModalWidget;

impl NativeWidget for ModalWidget {
    fn props_type(&self) -> &str {
        "{ open?: boolean; title?: string; message?: string; confirmLabel?: string; cancelLabel?: string; destructive?: boolean }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("confirm", "null"), ("cancel", "null"), ("dismiss", "null")]
    }

    fn doc(&self) -> Option<&str> {
        Some("Shows a centered native modal dialog with backdrop and confirm/cancel actions.")
    }

    fn accepts_children(&self) -> bool {
        true
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        if cx.prop_bool("open") == Some(false) {
            return div().into_any_element();
        }
        let p = crate::alert::window_palette(window, app);
        let title = clip(cx.prop_str("title").unwrap_or(""), 256).to_owned();
        let message = clip(cx.prop_str("message").unwrap_or(""), 4096).to_owned();
        let confirm_label = clip(cx.prop_str("confirmLabel").unwrap_or("OK"), 64).to_owned();
        let cancel_label = cx
            .prop_str("cancelLabel")
            .map(|label| clip(label, 64).to_owned());
        let confirm_kind = if cx.prop_bool("destructive").unwrap_or(false) {
            ButtonKind::Destructive
        } else {
            ButtonKind::Primary
        };
        let dismiss_emitter = cx.emitter.clone();
        let confirm_emitter = cx.emitter.clone();
        let cancel_emitter = cx.emitter;
        let cancel = cancel_label.map(|label| {
            PushButton::new(tab_faces::named(&cx.id, "cancel"), label, &p)
                .on_click(move |_, _, _| {
                    cancel_emitter.emit("cancel", &json!(null));
                })
                .into_any_element()
        });
        let confirm = PushButton::new(tab_faces::named(&cx.id, "confirm"), confirm_label, &p)
            .kind(confirm_kind)
            .on_click(move |_, _, _| {
                confirm_emitter.emit("confirm", &json!(null));
            })
            .into_any_element();
        let dialog = crate::primitives::sheets::Dialog::sheet(
            tab_faces::named(&cx.id, "dialog"),
            SheetSize::S,
            &p,
        )
        .selector("shell-modal-dialog")
        .on_dismiss(move |_, _| {
            dismiss_emitter.emit("dismiss", &json!(null));
        })
        .when(!title.is_empty(), |dialog| {
            dialog.child(crate::primitives::sheets::dialog_title(
                title, None, None, &p,
            ))
        })
        .when(!message.is_empty(), |dialog| {
            dialog.child(
                div()
                    .mt(px(space::M))
                    .whitespace_normal()
                    .text_color(p.text_secondary)
                    .child(message),
            )
        })
        .children(cx.children)
        .child(crate::primitives::sheets::dialog_actions(
            None,
            None,
            cancel.into_iter().chain([confirm]),
            &p,
        ));
        styled(
            div()
                .id(cx.id.clone())
                .debug_selector(|| "shell-modal".to_owned())
                .absolute()
                .inset_0()
                .child(dialog),
            cx.style,
        )
        .into_any_element()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EasingKind {
    Linear,
    EaseOut,
    EaseInOut,
    Spring,
}

impl EasingKind {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("linear") => Self::Linear,
            Some("ease-in-out") | Some("easeInOut") => Self::EaseInOut,
            Some("spring") => Self::Spring,
            _ => Self::EaseOut,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AnimChannel {
    current: f32,
    start: f32,
    target: f32,
    velocity: f32,
    elapsed: f32,
}

impl AnimChannel {
    fn new(value: f32) -> Self {
        Self {
            current: value,
            start: value,
            target: value,
            velocity: 0.0,
            elapsed: 0.0,
        }
    }

    fn set_target(&mut self, next: f32) {
        if (self.target - next).abs() > 0.001 {
            self.start = self.current;
            self.target = next;
            self.elapsed = 0.0;
        }
    }

    fn step(
        &mut self,
        dt: f32,
        easing: EasingKind,
        duration_secs: f32,
        stiffness: f32,
        damping: f32,
    ) -> bool {
        if (self.current - self.target).abs() <= 0.01 && self.velocity.abs() <= 0.05 {
            self.current = self.target;
            self.velocity = 0.0;
            return false;
        }
        match easing {
            EasingKind::Spring => {
                if dt <= 0.0 {
                    return true;
                }
                let mut remaining = dt.clamp(0.001, 0.05);
                let stiffness = stiffness.clamp(1.0, 2000.0);
                let damping = damping.clamp(0.0, 500.0);
                while remaining > 0.0 {
                    let step = remaining.min(1.0 / 120.0);
                    let denom = 1.0 + damping * step + stiffness * step * step;
                    self.velocity =
                        (self.velocity + stiffness * (self.target - self.current) * step) / denom;
                    self.current += self.velocity * step;
                    remaining -= step;
                }
                if (self.current - self.target).abs() <= 0.01 && self.velocity.abs() <= 0.05 {
                    self.current = self.target;
                    self.velocity = 0.0;
                    false
                } else {
                    true
                }
            }
            _ => {
                let dur = duration_secs.max(0.001);
                self.elapsed = (self.elapsed + dt.clamp(0.0, 0.1)).min(dur);
                let raw = (self.elapsed / dur).clamp(0.0, 1.0);
                let t = match easing {
                    EasingKind::Linear => raw,
                    EasingKind::EaseOut => 1.0 - (1.0 - raw).powi(3),
                    EasingKind::EaseInOut => {
                        if raw < 0.5 {
                            4.0 * raw * raw * raw
                        } else {
                            1.0 - (-2.0 * raw + 2.0).powi(3) / 2.0
                        }
                    }
                    EasingKind::Spring => raw,
                };
                self.current = self.start + (self.target - self.start) * t;
                if raw >= 1.0 {
                    self.current = self.target;
                    false
                } else {
                    true
                }
            }
        }
    }
}

struct AnimatedState {
    x: Option<AnimChannel>,
    y: Option<AnimChannel>,
    width: Option<AnimChannel>,
    height: Option<AnimChannel>,
    opacity: Option<AnimChannel>,
    radius: Option<AnimChannel>,
    last_frame: Instant,
    was_moving: bool,
}

#[derive(Clone, Copy)]
struct AnimSpec {
    easing: EasingKind,
    duration_secs: f32,
    stiffness: f32,
    damping: f32,
    reduce_motion: bool,
}

impl AnimatedState {
    fn new() -> Self {
        Self {
            x: None,
            y: None,
            width: None,
            height: None,
            opacity: None,
            radius: None,
            last_frame: motion_clock::now(),
            was_moving: false,
        }
    }

    fn update_channel(
        slot: &mut Option<AnimChannel>,
        target: Option<f32>,
        dt: f32,
        spec: AnimSpec,
    ) -> (Option<f32>, bool) {
        let Some(target) = target else {
            *slot = None;
            return (None, false);
        };
        let channel = slot.get_or_insert_with(|| AnimChannel::new(target));
        if spec.reduce_motion {
            channel.current = target;
            channel.start = target;
            channel.target = target;
            channel.velocity = 0.0;
            channel.elapsed = 0.0;
            return (Some(target), false);
        }
        channel.set_target(target);
        let moving = channel.step(
            dt,
            spec.easing,
            spec.duration_secs,
            spec.stiffness,
            spec.damping,
        );
        (Some(channel.current), moving)
    }
}

pub struct AnimatedWidget;

impl NativeWidget for AnimatedWidget {
    fn props_type(&self) -> &str {
        "{ x?: number; y?: number; width?: number; height?: number; opacity?: number; radius?: number; fill?: string; durationMs?: number; easing?: \"linear\" | \"ease-out\" | \"ease-in-out\" | \"spring\"; stiffness?: number; damping?: number }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("settle", "null")]
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Interpolates layout, opacity, and corner radius directly on GPUI's render thread at native frame rate without per-frame JS turns.",
        )
    }

    fn accepts_children(&self) -> bool {
        true
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let spec = AnimSpec {
            easing: EasingKind::parse(cx.prop_str("easing")),
            duration_secs: finite(cx.prop_f64("durationMs"), 1.0, 5000.0, 180.0) / 1000.0,
            stiffness: finite(cx.prop_f64("stiffness"), 10.0, 2000.0, 320.0),
            damping: finite(cx.prop_f64("damping"), 1.0, 200.0, 28.0),
            reduce_motion: app.reduce_motion(),
        };
        let target_x = bounded_f32(cx.prop_f64("x"), -MAX_COORD, MAX_COORD);
        let target_y = bounded_f32(cx.prop_f64("y"), -MAX_COORD, MAX_COORD);
        let target_w = bounded_f32(cx.prop_f64("width"), 0.0, MAX_COORD);
        let target_h = bounded_f32(cx.prop_f64("height"), 0.0, MAX_COORD);
        let target_opacity = bounded_f32(cx.prop_f64("opacity"), 0.0, 1.0);
        let target_radius = bounded_f32(cx.prop_f64("radius"), 0.0, MAX_COORD);
        let fill = cx
            .prop_str("fill")
            .and_then(|raw| parse_canvas_color(raw, cx.palette));
        let state = window.use_keyed_state(cx.id.clone(), app, |_, _| AnimatedState::new());
        let (x, y, w, h, opacity, radius, moving, settled) = state.update(app, |anim, _| {
            let now = motion_clock::now();
            let dt = now.saturating_duration_since(anim.last_frame).as_secs_f32();
            anim.last_frame = now;
            let (x, mx) = AnimatedState::update_channel(&mut anim.x, target_x, dt, spec);
            let (y, my) = AnimatedState::update_channel(&mut anim.y, target_y, dt, spec);
            let (w, mw) = AnimatedState::update_channel(&mut anim.width, target_w, dt, spec);
            let (h, mh) = AnimatedState::update_channel(&mut anim.height, target_h, dt, spec);
            let (op, mo) =
                AnimatedState::update_channel(&mut anim.opacity, target_opacity, dt, spec);
            let (rad, mr) =
                AnimatedState::update_channel(&mut anim.radius, target_radius, dt, spec);
            let moving = mx || my || mw || mh || mo || mr;
            let settled = anim.was_moving && !moving;
            anim.was_moving = moving;
            (x, y, w, h, op, rad, moving, settled)
        });
        if moving {
            window.request_animation_frame();
        } else if settled {
            cx.emitter.emit("settle", &json!(null));
        }
        let mut el = styled(
            div().debug_selector(|| "shell-animated".to_owned()),
            cx.style,
        );
        if let Some(x) = x {
            el = el.left(px(x));
        }
        if let Some(y) = y {
            el = el.top(px(y));
        }
        if let Some(w) = w {
            el = el.w(px(w));
        }
        if let Some(h) = h {
            el = el.h(px(h));
        }
        if let Some(opacity) = opacity {
            el = el.opacity(opacity);
        }
        if let Some(radius) = radius {
            el = el.rounded(px(radius));
        }
        if let Some(fill) = fill {
            el = el.bg(fill);
        }
        el.children(cx.children).into_any_element()
    }
}

pub fn register_ardia_widgets(registry: &mut NativeWidgetRegistry) -> Result<(), String> {
    register_widgets(
        registry,
        TabViewportWidget { allowed: true },
        WebViewWidget { origins: None },
    )
}

pub fn register_plugin_widgets(
    registry: &mut NativeWidgetRegistry,
    policy: &WidgetPolicy,
) -> Result<(), String> {
    let origins: Vec<String> = policy
        .webview_origins
        .iter()
        .filter(|origin| valid_origin_pattern(origin))
        .take(MAX_WEBVIEW_ORIGINS)
        .cloned()
        .collect();
    register_widgets(
        registry,
        TabViewportWidget {
            allowed: policy.tab_viewport,
        },
        WebViewWidget {
            origins: Some(origins.into()),
        },
    )
}

pub fn plugin_widgets(policy: &WidgetPolicy) -> NativeWidgetRegistry {
    let mut registry = NativeWidgetRegistry::new();
    if let Err(error) = register_plugin_widgets(&mut registry, policy) {
        log::error!(target: "ardia_ui::shell_widgets", "could not register plugin widgets: {error}");
    }
    registry
}

pub fn shell_palette(p: &crate::look::Palette) -> ardia_shell::ThemePalette {
    let mut palette = ardia_shell::ThemePalette::empty();
    for (name, color) in [
        ("background", p.card),
        ("surface", p.panel),
        ("surface-hover", p.row_hover),
        ("selected", p.row_selected),
        ("selection", p.selection),
        ("elevated", p.popover_fill),
        ("foreground", p.text),
        ("muted", p.text_secondary),
        ("accent", p.accent),
        ("accent-foreground", p.on_accent),
        ("border", p.divider),
        ("subtle", p.group_fill),
        ("danger", p.destructive),
        ("warning", p.warning),
        ("success", p.success),
    ] {
        palette.set(name, color);
    }
    palette
}

fn register_widgets(
    registry: &mut NativeWidgetRegistry,
    viewport: TabViewportWidget,
    webview: WebViewWidget,
) -> Result<(), String> {
    registry.register("NativeSlot", Arc::new(NativeSlotWidget))?;
    registry.register(
        "TabThumbnail",
        Arc::new(thumbnail::TabThumbnailWidget(viewport.allowed)),
    )?;
    registry.register("TabViewport", Arc::new(viewport))?;
    registry.register("DockArea", Arc::new(DockAreaWidget))?;
    registry.register("LiquidGlass", Arc::new(LiquidGlassWidget))?;
    registry.register("TextInput", Arc::new(TextInputWidget))?;
    registry.register("VirtualList", Arc::new(VirtualListWidget))?;
    registry.register("Markdown", Arc::new(MarkdownWidget))?;
    registry.register("WebView", Arc::new(webview))?;
    registry.register("ScrollView", Arc::new(ScrollViewWidget))?;
    registry.register("Icon", Arc::new(IconWidget))?;
    registry.register("Canvas", Arc::new(CanvasWidget))?;
    registry.register("Favicon", Arc::new(FaviconWidget))?;
    registry.register("Modal", Arc::new(ModalWidget))?;
    registry.register("Animated", Arc::new(AnimatedWidget))?;
    registry.register("PinnedTile", Arc::new(tab_faces::PinnedTileWidget))?;
    registry.register("TabRow", Arc::new(tab_faces::TabRowWidget))?;
    registry.register("StripTab", Arc::new(tab_faces::StripTabWidget))?;
    registry.register("PinnedFolder", Arc::new(group_faces::PinnedFolderWidget))?;
    registry.register("TabGroup", Arc::new(group_faces::TabGroupWidget))?;
    registry.register("TabHoverCard", Arc::new(card_faces::TabHoverCardWidget))?;
    for slot in SlotId::ALL {
        registry.register_slot(slot.as_str(), Arc::new(SlotContent(*slot)))?;
    }
    Ok(())
}

pub fn ardia_widgets() -> NativeWidgetRegistry {
    let mut registry = NativeWidgetRegistry::new();
    if let Err(error) = register_ardia_widgets(&mut registry) {
        log::error!(target: "ardia_ui::shell_widgets", "could not register Ardia widgets: {error}");
    }
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_selections_follow_the_host_palette() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            let palette = shell_palette(&p);
            assert_eq!(palette.get("selection"), Some(p.selection));
            assert_eq!(palette.get("selected"), Some(p.row_selected));
            for name in ardia_shell::ThemePalette::TOKENS {
                assert!(palette.get(name).is_some(), "{name}");
            }
        }
    }

    #[test]
    fn a_spring_holds_still_while_the_clock_does_not_move() {
        let mut channel = AnimChannel::new(0.0);
        channel.set_target(100.0);
        for _ in 0..5 {
            assert!(channel.step(0.0, EasingKind::Spring, 0.3, 300.0, 30.0));
        }
        assert_eq!(
            channel.current, 0.0,
            "renders at a frozen clock leave the spring where it was"
        );
        assert!(channel.step(1.0 / 60.0, EasingKind::Spring, 0.3, 300.0, 30.0));
        assert!(channel.current > 0.0, "a real frame still moves it");
    }

    #[test]
    fn every_standard_widget_is_registered_once_and_typed() {
        let registry = ardia_widgets();
        let names: Vec<&str> = registry.names().collect();
        for widget in ardia_shell::STANDARD_WIDGETS {
            assert!(names.contains(widget), "{widget} is missing");
        }
        assert_eq!(names.len(), ardia_shell::STANDARD_WIDGETS.len());
        assert!(registry.get("ScrollView").unwrap().accepts_children());
        assert!(!registry.get("Icon").unwrap().accepts_children());
        assert_eq!(registry.slot_names().count(), SlotId::ALL.len());
        let mut again = registry.clone();
        assert!(register_ardia_widgets(&mut again).is_err());
    }

    #[test]
    fn a_snapshot_from_before_the_worker_saw_the_latest_keystroke_never_overwrites_it() {
        let mut guard = EchoGuard::default();
        assert_eq!(guard.resolve(Some(""), 0, "", true), None);
        guard.posted(1);
        guard.posted(2);
        assert_eq!(
            guard.resolve(Some("a"), 1, "ab", true),
            None,
            "a snapshot rendered before the worker saw ab never touches the field"
        );
        assert_eq!(
            guard.resolve(Some("ab"), 2, "ab", true),
            None,
            "the echo of the latest keystroke matches the field"
        );
        assert_eq!(
            guard.resolve(Some("ab"), 2, "ab", true),
            None,
            "a redraw of the same answer is a no-op"
        );
        assert_eq!(
            guard.resolve(Some("AB"), 2, "ab", true),
            Some("AB".to_owned()),
            "a value the user never typed is an external update and applies while focused"
        );
        guard.posted(3);
        assert_eq!(
            guard.resolve(Some("AB"), 2, "ABc", true),
            None,
            "a redraw from before the worker saw ABc keeps the newer typing"
        );
        assert_eq!(guard.resolve(Some("ABc"), 3, "ABc", true), None);
        assert_eq!(
            guard.resolve(Some("ABc"), 3, "ABcd", false),
            Some("ABc".to_owned()),
            "an unfocused field follows its value once the worker caught up"
        );
    }

    #[test]
    fn a_submit_reset_applies_even_when_the_value_never_visibly_changed() {
        let mut guard = EchoGuard::default();
        assert_eq!(guard.resolve(Some(""), 0, "", true), None);
        guard.posted(1);
        guard.posted(2);
        guard.posted(3);
        assert_eq!(
            guard.resolve(Some(""), 2, "hi", true),
            None,
            "nothing is reset until the worker answers the submit"
        );
        assert_eq!(
            guard.resolve(Some(""), 3, "hi", true),
            Some(String::new()),
            "the edits and submit coalesced into one snapshot whose value is still empty"
        );
        assert_eq!(
            guard.resolve(Some(""), 3, "x", true),
            None,
            "a later redraw of the same answer never wipes text typed before its event is posted"
        );
        guard.posted(4);
        assert_eq!(guard.resolve(Some("x"), 4, "x", true), None);
        guard.posted(5);
        assert_eq!(
            guard.resolve(Some(""), 5, "x", true),
            Some(String::new()),
            "a reset that changes the value applies too"
        );
        assert_eq!(
            guard.resolve(Some("external"), 5, "", true),
            Some("external".to_owned()),
            "an external update still applies after a submit reset"
        );
    }

    #[test]
    fn a_rejected_keystroke_is_undone_even_when_the_value_did_not_change() {
        let mut guard = EchoGuard::default();
        assert_eq!(guard.resolve(Some("A"), 0, "A", true), None);
        guard.posted(1);
        assert_eq!(
            guard.resolve(Some("A"), 1, "Ab", true),
            Some("A".to_owned()),
            "the answer to the latest keystroke applies even when it equals the previous value"
        );
        guard.posted(2);
        assert_eq!(
            guard.resolve(Some("A"), 1, "Ac", true),
            None,
            "a redraw from before the worker saw the keystroke keeps the typing"
        );
        assert_eq!(
            guard.resolve(Some("AC"), 2, "Ac", true),
            Some("AC".to_owned()),
            "a normalized answer replaces the typed text"
        );
    }

    #[test]
    fn clipping_keeps_characters_whole() {
        assert_eq!(clip("héllo", 2), "h");
        assert_eq!(clip("abc", 8), "abc");
    }

    #[test]
    fn webview_urls_refuse_dangerous_schemes() {
        for bad in [
            "file:///etc/passwd",
            "ardia://settings",
            "javascript:alert(1)",
            "data:text/html,<script>",
            "blob:https://example.com/x",
            "about:config",
            "chrome://settings",
            "https://user@example.com/",
            "https://exa mple.com/",
            "",
        ] {
            assert!(!safe_webview_url(bad), "{bad}");
        }
        for good in [
            "https://example.com/",
            "http://localhost:3000/app",
            "about:blank",
            "https://[::1]:8443/",
            "HTTPS://Example.COM/path?q#f",
        ] {
            assert!(safe_webview_url(good), "{good}");
        }
    }

    #[test]
    fn webview_urls_must_match_an_approved_origin() {
        let origins = vec![
            "https://example.com".to_owned(),
            "https://*.opencode.ai".to_owned(),
            "http://localhost:3000".to_owned(),
        ];
        assert!(webview_url_allowed("https://example.com/a", &origins));
        assert!(webview_url_allowed("https://api.opencode.ai/x", &origins));
        assert!(webview_url_allowed("http://localhost:3000/", &origins));
        assert!(!webview_url_allowed("https://opencode.ai/", &origins));
        assert!(!webview_url_allowed(
            "https://evil.com/?https://example.com",
            &origins
        ));
        assert!(!webview_url_allowed(
            "https://example.com.evil.com/",
            &origins
        ));
        assert!(!webview_url_allowed("http://example.com/", &origins));
        assert!(!webview_url_allowed("http://localhost:3001/", &origins));
        assert!(!webview_url_allowed("javascript:alert(1)", &origins));
        assert!(!webview_url_allowed("https://example.com/", &[]));
        assert!(valid_origin_pattern("https://*.example.com"));
        assert!(!valid_origin_pattern("https://example.com/path"));
        assert!(!valid_origin_pattern("file:///"));
    }

    #[test]
    fn plugin_widgets_follow_the_policy() {
        let closed = plugin_widgets(&WidgetPolicy::default());
        let open = plugin_widgets(&WidgetPolicy {
            tab_viewport: true,
            webview_origins: vec!["https://example.com".into(), "javascript:x".into()],
        });
        for registry in [&closed, &open] {
            for widget in ardia_shell::STANDARD_WIDGETS {
                assert!(registry.get(widget).is_some(), "{widget}");
            }
        }
    }

    #[test]
    fn icon_names_cover_the_native_catalog() {
        for variant in Icon::ALL {
            assert_eq!(named_icon(&format!("{variant:?}")), Some(*variant));
        }
        assert_eq!(named_icon("Search"), Some(Icon::Search));
        assert_eq!(named_icon("doc.text.magnifyingglass"), None);
    }

    #[test]
    fn canvas_supports_dense_rounded_overlays_and_caps_the_radius() {
        let rect = json!({"type":"roundedRect", "r": 20, "w": 8, "h": 10, "fill":"accent"});
        let commands = serde_json::Value::Array(vec![rect; 16_385]);
        let ops = parse_draw_ops(Some(&commands), &ardia_shell::ThemePalette::dark());
        assert_eq!(ops.len(), 16_384);
        assert!(matches!(ops[0], DrawOp::Rect { radius: 4.0, .. }));
    }

    #[test]
    fn canvas_commands_parse_colors_and_primitives() {
        let palette = ardia_shell::ThemePalette::dark();
        assert!(parse_canvas_color("accent", &palette).is_some());
        assert!(parse_canvas_color("#ff8800", &palette).is_some());
        assert!(parse_canvas_color("#ff880080", &palette).is_some());
        assert!(parse_canvas_color("#f80", &palette).is_some());
        assert!(parse_canvas_color("#éa", &palette).is_none());
        assert!(parse_canvas_color("not-a-color", &palette).is_none());
        let commands = json!([
            { "type": "rect", "x": 1, "y": 2, "w": 30, "h": 10, "radius": 4, "fill": "accent" },
            { "type": "line", "x1": 0, "y1": 0, "x2": 1e300, "y2": -1e300, "stroke": "#ffffff", "width": 2 },
            { "type": "polyline", "points": [[0, 10], [20, 5], [1e300, 15]], "stroke": "accent" },
            { "type": "circle", "cx": 12, "cy": 12, "r": 5, "fill": "#ff0000" },
            { "type": "rect", "x": 0, "y": 0, "w": 0, "h": 10, "fill": "#fff" }
        ]);
        let ops = parse_draw_ops(Some(&commands), &palette);
        assert_eq!(ops.len(), 4);
        if let DrawOp::Line { x2, y2, .. } = &ops[1] {
            assert!(x2.is_finite() && y2.is_finite());
        } else {
            panic!("expected line op");
        }
        let mut slot = Some(AnimChannel::new(0.0));
        let (snapped, moving) = AnimatedState::update_channel(
            &mut slot,
            Some(80.0),
            0.016,
            AnimSpec {
                easing: EasingKind::Spring,
                duration_secs: 0.18,
                stiffness: 320.0,
                damping: 28.0,
                reduce_motion: true,
            },
        );
        assert_eq!(snapped, Some(80.0));
        assert!(!moving);
    }

    #[test]
    fn host_animated_channels_converge_with_spring_and_ease_out() {
        let mut spring = AnimChannel::new(0.0);
        spring.set_target(100.0);
        let mut steps = 0;
        while spring.step(0.016, EasingKind::Spring, 0.18, 320.0, 28.0) && steps < 200 {
            steps += 1;
        }
        assert!(steps > 1 && steps < 200, "steps={steps}");
        assert!((spring.current - 100.0).abs() <= 0.02);

        let mut eased = AnimChannel::new(0.0);
        eased.set_target(1.0);
        assert!(eased.step(0.09, EasingKind::EaseOut, 0.18, 320.0, 28.0));
        assert!(eased.current > 0.5 && eased.current < 1.0);
        assert!(!eased.step(0.10, EasingKind::EaseOut, 0.18, 320.0, 28.0));
        assert_eq!(eased.current, 1.0);

        let mut overdamped = AnimChannel::new(0.0);
        overdamped.set_target(100.0);
        for _ in 0..400 {
            overdamped.step(1.0 / 60.0, EasingKind::Spring, 0.18, 1000.0, 200.0);
            assert!(overdamped.current.is_finite());
            assert!(overdamped.velocity.is_finite());
            assert!(overdamped.current >= -1.0 && overdamped.current <= 105.0);
        }
        assert!((overdamped.current - 100.0).abs() <= 0.1);
    }
}
