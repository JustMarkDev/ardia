use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Element, ElementId, Image, ImageFormat, InteractiveElement,
    IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Refineable, ScrollDelta, ScrollEvent, SharedString, SharedUri,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, div, px,
};
use serde_json::{Value as JsonValue, json};

use crate::runtime::{Coalesce, EventSink};
use crate::snapshot::{MAX_DEPTH, Node, NodeKind, Snapshot};
use crate::style::{CompiledStyle, ThemePalette, sanitize_px};
use crate::widgets::{NativeWidgetRegistry, WidgetContext, WidgetEmitter};

pub type ImagePolicy = Arc<dyn Fn(&ImageKind) -> bool + Send + Sync>;
pub type ImageLoader = Arc<dyn Fn(ImageKind) -> Option<gpui::ImageSource> + Send + Sync>;

pub struct Materializer<'a> {
    pub snapshot: &'a Arc<Snapshot>,
    pub widgets: &'a NativeWidgetRegistry,
    pub palette: &'a ThemePalette,
    pub sink: &'a EventSink,
    pub image_loader: Option<&'a ImageLoader>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterializeStats {
    pub elements: u32,
    pub skipped: u32,
}

struct Walk<'a> {
    path: &'a mut String,
    stats: &'a mut MaterializeStats,
    window: &'a mut Window,
    cx: &'a mut App,
}

impl Materializer<'_> {
    pub fn build(&self, window: &mut Window, cx: &mut App) -> (AnyElement, MaterializeStats) {
        let mut stats = MaterializeStats::default();
        let element = if self.snapshot.nodes.is_empty() {
            div().into_any_element()
        } else {
            let mut path = String::new();
            push_segment(&mut path, self.snapshot.nodes[0].key.as_deref(), 0);
            let mut walk = Walk {
                path: &mut path,
                stats: &mut stats,
                window,
                cx,
            };
            self.node(0, 0, &mut walk)
        };
        (element, stats)
    }

    fn node(&self, index: u32, depth: usize, walk: &mut Walk<'_>) -> AnyElement {
        let Some(node) = self.snapshot.nodes.get(index as usize) else {
            walk.stats.skipped += 1;
            return div().into_any_element();
        };
        if depth > MAX_DEPTH {
            walk.stats.skipped += 1;
            return div().into_any_element();
        }
        walk.stats.elements += 1;
        let style = self.snapshot.style(node).map(Arc::as_ref);
        match &node.kind {
            NodeKind::Div => self.div(index, node, style, depth, walk),
            NodeKind::Text(text) => text.clone().into_any_element(),
            NodeKind::Svg(path) => {
                let mut element = gpui::svg().size(px(16.0));
                if is_asset_path(path) {
                    element = element.path(path.clone());
                }
                if let Some(color) = self.palette.get("foreground") {
                    element = element.text_color(color);
                }
                self.finish(element, index, node, style)
            }
            NodeKind::Image(source) => {
                let resolved = match (resolve_image_source(source), self.image_loader) {
                    (Some(kind), Some(loader)) => loader(kind),
                    (Some(ImageKind::Asset(asset)), None) => Some(gpui::ImageSource::from(asset)),
                    (Some(ImageKind::Inline(image)), None) => Some(gpui::ImageSource::from(image)),
                    _ => None,
                };
                match resolved {
                    Some(image_source) => self.finish(gpui::img(image_source), index, node, style),
                    None => self.finish(div(), index, node, style),
                }
            }
            NodeKind::Widget(widget) => {
                let id = path_id(walk.path);
                let emitter = WidgetEmitter::new(
                    self.sink.clone(),
                    self.snapshot.generation,
                    self.snapshot.event_seq,
                    &widget.events,
                );
                let mut children = Vec::with_capacity(node.children.len());
                for (position, child) in node.children.iter().enumerate() {
                    if *child <= index {
                        walk.stats.skipped += 1;
                        continue;
                    }
                    let parent = walk.path.len();
                    let key = self
                        .snapshot
                        .nodes
                        .get(*child as usize)
                        .and_then(|child| child.key.as_deref());
                    push_segment(walk.path, key, position);
                    children.push(self.node(*child, depth + 1, walk));
                    walk.path.truncate(parent);
                }
                match self.widgets.get(&widget.name) {
                    Some(native) => self.guarded(&widget.name, || {
                        native.render(
                            WidgetContext {
                                view: self.sink.view(),
                                id,
                                props: &widget.props,
                                style,
                                palette: self.palette,
                                emitter,
                                children,
                                image_loader: self.image_loader,
                            },
                            walk.window,
                            walk.cx,
                        )
                    }),
                    None => self.placeholder(format!("Unknown widget <{}>", widget.name)),
                }
            }
            NodeKind::Slot(name) => match self.widgets.slot(name) {
                Some(content) => {
                    let id = path_id(walk.path);
                    let emitter = WidgetEmitter::new(
                        self.sink.clone(),
                        self.snapshot.generation,
                        self.snapshot.event_seq,
                        &[],
                    );
                    self.guarded(name, || {
                        content.render(
                            WidgetContext {
                                view: self.sink.view(),
                                id,
                                props: &JsonValue::Null,
                                style,
                                palette: self.palette,
                                emitter,
                                children: Vec::new(),
                                image_loader: self.image_loader,
                            },
                            walk.window,
                            walk.cx,
                        )
                    })
                }
                None => div().into_any_element(),
            },
        }
    }

    fn guarded(&self, name: &SharedString, render: impl FnOnce() -> AnyElement) -> AnyElement {
        match catch_unwind(AssertUnwindSafe(render)) {
            Ok(element) => element,
            Err(_) => {
                log::error!(target: "ardia_shell", "native widget {name} panicked while rendering");
                self.placeholder(format!("<{name}> failed to render"))
            }
        }
    }

    fn placeholder(&self, message: String) -> AnyElement {
        let mut element = div().px(px(6.0)).py(px(2.0)).rounded(px(4.0)).text_xs();
        if let Some(color) = self.palette.get("danger") {
            element = element.text_color(color).border_1().border_color(color);
        }
        element.child(message).into_any_element()
    }

    fn element_id(&self, index: u32, node: &Node) -> ElementId {
        match &node.key {
            Some(key) => ElementId::Name(key.clone()),
            None => {
                ElementId::NamedInteger(SharedString::new_static("shell-node"), u64::from(index))
            }
        }
    }

    fn div(
        &self,
        index: u32,
        node: &Node,
        style: Option<&CompiledStyle>,
        depth: usize,
        walk: &mut Walk<'_>,
    ) -> AnyElement {
        let mut element = div();
        for (position, child) in node.children.iter().enumerate() {
            if *child <= index {
                walk.stats.skipped += 1;
                continue;
            }
            let parent = walk.path.len();
            let key = self
                .snapshot
                .nodes
                .get(*child as usize)
                .and_then(|child| child.key.as_deref());
            push_segment(walk.path, key, position);
            element = element.child(self.node(*child, depth + 1, walk));
            walk.path.truncate(parent);
        }
        self.finish(element, index, node, style)
    }

    fn finish<E>(
        &self,
        mut element: E,
        index: u32,
        node: &Node,
        style: Option<&CompiledStyle>,
    ) -> AnyElement
    where
        E: Element + InteractiveElement + Styled + 'static,
    {
        if let Some(style) = style {
            element.style().refine(&style.base);
            if let Some(hover) = &style.hover {
                let hover = hover.clone();
                element = element.hover(move |base| refined(base, &hover));
            }
        }
        let handlers = node.handlers;
        let generation = self.snapshot.generation;
        if let Some(handler) = handlers.mouse_down {
            let sink = self.sink.clone();
            element =
                element.on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, _| {
                    sink.send(
                        generation,
                        handler,
                        &mouse_payload(event.position, event.modifiers, Some(event.click_count)),
                    );
                });
        }
        if let Some(handler) = handlers.mouse_up {
            let sink = self.sink.clone();
            element = element.on_mouse_up(MouseButton::Left, move |event: &MouseUpEvent, _, _| {
                sink.send(
                    generation,
                    handler,
                    &mouse_payload(event.position, event.modifiers, Some(event.click_count)),
                );
            });
        }
        if let Some(handler) = handlers.mouse_move {
            let sink = self.sink.clone();
            element = element.on_mouse_move(move |event: &MouseMoveEvent, _, _| {
                sink.send_coalesced(
                    generation,
                    handler,
                    &mouse_payload(event.position, event.modifiers, None),
                    Coalesce::Latest,
                );
            });
        }
        if let Some(handler) = handlers.scroll {
            let sink = self.sink.clone();
            element = element.on_scroll(move |event: &ScrollEvent, _, _| {
                let (dx, dy, unit) = match event.delta {
                    ScrollDelta::Pixels(delta) => {
                        (f32::from(delta.x), f32::from(delta.y), "pixels")
                    }
                    ScrollDelta::Lines(delta) => (delta.x, delta.y, "lines"),
                };
                sink.send_coalesced(
                    generation,
                    handler,
                    &json!({ "dx": finite(dx), "dy": finite(dy), "unit": unit }),
                    Coalesce::SumScroll,
                );
            });
        }
        let needs_id = handlers.any_stateful()
            || style.is_some_and(|style| style.needs_id)
            || node.key.is_some();
        if !needs_id {
            return element.into_any_element();
        }
        let mut element = element.id(self.element_id(index, node));
        if let Some(active) = style.and_then(|style| style.active.clone()) {
            element = element.active(move |base| refined(base, &active));
        }
        if let Some(handler) = handlers.click {
            let sink = self.sink.clone();
            element = element.on_click(move |event: &ClickEvent, _, _| {
                let count = match event {
                    ClickEvent::Mouse(mouse) => Some(mouse.down.click_count),
                    _ => None,
                };
                sink.send(
                    generation,
                    handler,
                    &mouse_payload(event.position(), event.modifiers(), count),
                );
            });
        }
        if let Some(handler) = handlers.hover {
            let sink = self.sink.clone();
            element = element.on_hover(move |hovered: &bool, _, _| {
                sink.send_coalesced(
                    generation,
                    handler,
                    &json!({ "hovered": *hovered }),
                    Coalesce::Latest,
                );
            });
        }
        element.into_any_element()
    }
}

fn push_segment(path: &mut String, key: Option<&str>, position: usize) {
    use std::fmt::Write;
    let _ = match key {
        Some(key) => write!(path, "/k{}:{key}", key.len()),
        None => write!(path, "/p{position}"),
    };
}

fn path_id(path: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("shell-node{path}")))
}

pub const MAX_ASSET_PATH_BYTES: usize = 1024;
pub const MAX_IMAGE_URI_BYTES: usize = 8 * 1024;
pub const MAX_INLINE_IMAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_LOCAL_IMAGE_BYTES: usize = 16 * 1024 * 1024;

pub fn is_asset_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_ASSET_PATH_BYTES
        && !path.starts_with(['/', '~'])
        && !path.contains([':', '\\', '\0', '?', '#', '%'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

#[derive(Clone, Debug)]
pub enum ImageKind {
    Asset(SharedString),
    Uri(SharedUri),
    File(PathBuf),
    Inline(Arc<Image>),
}

fn image_format(mime: &str) -> Option<ImageFormat> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        "image/gif" => Some(ImageFormat::Gif),
        "image/svg+xml" => Some(ImageFormat::Svg),
        "image/bmp" => Some(ImageFormat::Bmp),
        "image/x-icon" | "image/vnd.microsoft.icon" | "image/ico" => Some(ImageFormat::Ico),
        _ => None,
    }
}

fn decode_percent_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[index + 1] as char).to_digit(16)?;
            let lo = (bytes[index + 2] as char).to_digit(16)?;
            let byte = ((hi << 4) | lo) as u8;
            if byte == 0 {
                return None;
            }
            out.push(byte);
            index += 3;
        } else {
            if bytes[index] == 0 {
                return None;
            }
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;
    for &byte in input {
        if byte.is_ascii_whitespace() {
            continue;
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                pad += 1;
                0
            }
            _ => return None,
        };
        if pad > 0 && byte != b'=' {
            return None;
        }
        buf[count] = val;
        count += 1;
        if count == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad < 1 {
                out.push((buf[2] << 6) | buf[3]);
            }
            if pad > 2 {
                return None;
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(out)
}

fn decode_data_image(source: &str) -> Option<Arc<Image>> {
    let rest = source
        .strip_prefix("data:")
        .or_else(|| source.strip_prefix("DATA:"))?;
    let (meta, body) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?;
    let format = image_format(mime)?;
    let max_encoded = (MAX_INLINE_IMAGE_BYTES / 3 + 2) * 4;
    if body.len() > max_encoded {
        return None;
    }
    let bytes = decode_base64(body.as_bytes())?;
    if bytes.is_empty() || bytes.len() > MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

fn is_http_uri(source: &str) -> bool {
    if source.len() > MAX_IMAGE_URI_BYTES
        || source.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let lower = source.get(..8).unwrap_or(source).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn is_windows_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn local_image_path(source: &str) -> Option<PathBuf> {
    if source.is_empty() || source.len() > MAX_IMAGE_URI_BYTES || source.contains('\0') {
        return None;
    }
    if let Some(rest) = source
        .strip_prefix("file://")
        .or_else(|| source.strip_prefix("FILE://"))
    {
        let stripped = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = decode_percent_path(stripped)?;
        #[cfg(windows)]
        let decoded = decoded
            .strip_prefix('/')
            .filter(|rest| is_windows_drive(rest))
            .map(str::to_owned)
            .unwrap_or(decoded);
        let path = PathBuf::from(decoded);
        return path.is_absolute().then_some(path);
    }
    if source.starts_with('/') || is_windows_drive(source) {
        return Some(PathBuf::from(source));
    }
    None
}

pub fn resolve_image_source_with_policy(
    source: &str,
    policy: Option<&ImagePolicy>,
) -> Option<ImageKind> {
    let kind = resolve_image_source(source)?;
    match &kind {
        ImageKind::Asset(_) | ImageKind::Inline(_) => Some(kind),
        ImageKind::Uri(_) | ImageKind::File(_) => {
            policy.is_some_and(|allow| allow(&kind)).then_some(kind)
        }
    }
}

pub fn resolve_image_source(source: &str) -> Option<ImageKind> {
    if is_asset_path(source) {
        return Some(ImageKind::Asset(SharedString::from(source.to_owned())));
    }
    if is_http_uri(source) {
        return Some(ImageKind::Uri(SharedUri::from(source.to_owned())));
    }
    if let Some(image) = decode_data_image(source) {
        return Some(ImageKind::Inline(image));
    }
    local_image_path(source).map(ImageKind::File)
}

fn refined(mut base: StyleRefinement, extra: &StyleRefinement) -> StyleRefinement {
    base.refine(extra);
    base
}

fn finite(value: f32) -> f32 {
    sanitize_px(value).unwrap_or(0.0)
}

pub fn modifiers_payload(modifiers: Modifiers) -> JsonValue {
    json!({
        "shift": modifiers.shift,
        "control": modifiers.control,
        "alt": modifiers.alt,
        "platform": modifiers.platform,
    })
}

fn mouse_payload(
    position: Point<Pixels>,
    modifiers: Modifiers,
    clicks: Option<usize>,
) -> JsonValue {
    json!({
        "x": finite(f32::from(position.x)),
        "y": finite(f32::from(position.y)),
        "clickCount": clicks.unwrap_or(0),
        "modifiers": modifiers_payload(modifiers),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget_path(keys: &[(Option<&str>, usize)]) -> String {
        let mut path = String::new();
        for (key, position) in keys {
            push_segment(&mut path, *key, *position);
        }
        path
    }

    #[test]
    fn widget_paths_follow_keyed_ancestors_and_cannot_collide() {
        let row_a = widget_path(&[(None, 0), (Some("a"), 0), (None, 1)]);
        let moved_a = widget_path(&[(None, 0), (Some("a"), 1), (None, 1)]);
        assert_eq!(
            row_a, moved_a,
            "a keyed row keeps its path wherever it sits"
        );
        assert_ne!(
            widget_path(&[(None, 0), (Some("a/k1:b"), 0)]),
            widget_path(&[(None, 0), (Some("a"), 0), (Some("b"), 0)]),
            "length prefixes keep keys that look like paths apart"
        );
        assert_ne!(
            widget_path(&[(None, 0), (None, 0), (None, 1)]),
            widget_path(&[(None, 0), (None, 1), (None, 0)])
        );
    }

    #[test]
    fn only_plain_relative_asset_paths_reach_gpui() {
        for accepted in ["icons/close.svg", "brand/logo.png", "a.png"] {
            assert!(is_asset_path(accepted), "{accepted}");
        }
        for refused in [
            "",
            "https://tracker.example/pixel.png",
            "http://127.0.0.1:8080/a.png",
            "data:image/png;base64,AAAA",
            "file:///etc/passwd",
            "/etc/passwd",
            "~/Documents/a.png",
            "../outside.png",
            "icons/../../outside.png",
            "icons//a.png",
            "C:\\Windows\\a.png",
            "c:a.png",
            "a.png?x=1",
            "a.png#frag",
            "%2e%2e/a.png",
            "a\0.png",
        ] {
            assert!(!is_asset_path(refused), "{refused:?}");
        }
        assert!(!is_asset_path(&"a".repeat(MAX_ASSET_PATH_BYTES + 1)));
    }

    #[test]
    fn image_sources_accept_assets_http_file_and_data_uris() {
        assert!(matches!(
            resolve_image_source("icons/close.png"),
            Some(ImageKind::Asset(_))
        ));
        assert!(matches!(
            resolve_image_source("https://example.com/favicon.png"),
            Some(ImageKind::Uri(_))
        ));
        assert!(matches!(
            resolve_image_source("http://127.0.0.1:8080/thumb.jpg"),
            Some(ImageKind::Uri(_))
        ));
        #[cfg(not(windows))]
        {
            assert!(matches!(
                resolve_image_source("file:///tmp/fav%20icon.png"),
                Some(ImageKind::File(path)) if path == std::path::Path::new("/tmp/fav icon.png")
            ));
            assert!(matches!(
                resolve_image_source("/tmp/local.png"),
                Some(ImageKind::File(path)) if path == std::path::Path::new("/tmp/local.png")
            ));
        }
        #[cfg(windows)]
        {
            assert!(matches!(
                resolve_image_source("file:///C:/tmp/fav%20icon.png"),
                Some(ImageKind::File(path)) if path == std::path::Path::new("C:/tmp/fav icon.png")
            ));
            assert!(matches!(
                resolve_image_source("C:/tmp/local.png"),
                Some(ImageKind::File(path)) if path == std::path::Path::new("C:/tmp/local.png")
            ));
        }
        assert!(matches!(
            resolve_image_source("data:image/png;base64,iVBORw0KGgo="),
            Some(ImageKind::Inline(_))
        ));
        assert!(resolve_image_source("javascript:alert(1)").is_none());
        assert!(resolve_image_source("data:text/html;base64,PGgxPg==").is_none());
        assert!(resolve_image_source("../escape.png").is_none());
    }

    #[test]
    fn image_policy_blocks_network_and_file_sources_by_default() {
        assert!(matches!(
            resolve_image_source_with_policy("icons/close.png", None),
            Some(ImageKind::Asset(_))
        ));
        assert!(matches!(
            resolve_image_source_with_policy("data:image/png;base64,iVBORw0KGgo=", None),
            Some(ImageKind::Inline(_))
        ));
        assert!(resolve_image_source_with_policy("https://example.com/a.png", None).is_none());
        assert!(resolve_image_source_with_policy("http://127.0.0.1:8080/a.png", None).is_none());
        assert!(resolve_image_source_with_policy("file:///tmp/local.png", None).is_none());
        assert!(resolve_image_source_with_policy("/tmp/local.png", None).is_none());

        let policy: ImagePolicy = Arc::new(|kind| match kind {
            ImageKind::Uri(uri) => uri.as_ref().starts_with("https://allowed.example/"),
            ImageKind::File(path) => path.starts_with("/allowed/"),
            _ => true,
        });
        assert!(
            resolve_image_source_with_policy("https://allowed.example/a.png", Some(&policy))
                .is_some()
        );
        assert!(
            resolve_image_source_with_policy("https://blocked.example/a.png", Some(&policy))
                .is_none()
        );
        assert!(resolve_image_source_with_policy("/allowed/pic.png", Some(&policy)).is_some());
        assert!(resolve_image_source_with_policy("/etc/passwd", Some(&policy)).is_none());
    }
}
