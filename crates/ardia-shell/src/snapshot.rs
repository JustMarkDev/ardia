use std::collections::HashMap;
use std::sync::Arc;

use gpui::SharedString;
use serde::Deserialize;
use serde_json::Value as JsonValue;
use smallvec::SmallVec;

use crate::engine::HandlerId;
use crate::style::{CompiledStyle, StyleCache};

pub const MAX_DEPTH: usize = 96;
pub const MAX_NODES: usize = 50_000;
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_IMAGE_SOURCE_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_WIRE_BYTES: usize = 8 * 1024 * 1024;
const IMAGE_KIND: u8 = 3;
const WIDGET_KIND: u8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handlers {
    pub click: Option<HandlerId>,
    pub mouse_down: Option<HandlerId>,
    pub mouse_up: Option<HandlerId>,
    pub mouse_move: Option<HandlerId>,
    pub hover: Option<HandlerId>,
    pub scroll: Option<HandlerId>,
    pub pinch: Option<HandlerId>,
    pub key_down: Option<HandlerId>,
}

impl Handlers {
    pub fn any_stateful(&self) -> bool {
        self.click.is_some() || self.hover.is_some()
    }

    pub fn any(&self) -> bool {
        self.click.is_some()
            || self.mouse_down.is_some()
            || self.mouse_up.is_some()
            || self.mouse_move.is_some()
            || self.hover.is_some()
            || self.scroll.is_some()
            || self.pinch.is_some()
    }
}

#[derive(Debug)]
pub struct WidgetNode {
    pub name: SharedString,
    pub props: JsonValue,
    pub events: Vec<(SharedString, HandlerId)>,
}

#[derive(Clone, Debug)]
pub enum NodeKind {
    Div,
    Text(SharedString),
    Svg(SharedString),
    Image(SharedString),
    Widget(Arc<WidgetNode>),
    Slot(SharedString),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub style: Option<u32>,
    pub handlers: Handlers,
    pub key: Option<SharedString>,
    pub children: SmallVec<[u32; 4]>,
}

impl Node {
    pub fn div() -> Self {
        Self {
            kind: NodeKind::Div,
            style: None,
            handlers: Handlers::default(),
            key: None,
            children: SmallVec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotStats {
    pub nodes: u32,
    pub dropped_for_depth: u32,
    pub dropped_for_size: u32,
    pub unknown_classes: u32,
}

#[derive(Debug)]
pub struct Snapshot {
    pub generation: u64,
    pub event_seq: u64,
    pub nodes: Vec<Node>,
    pub styles: Vec<Arc<CompiledStyle>>,
    pub key_handlers: Vec<HandlerId>,
    pub stats: SnapshotStats,
}

#[derive(Deserialize)]
struct Wire {
    g: u64,
    n: Vec<WireNode>,
}

#[derive(Deserialize)]
struct WireNode(
    u8,
    Option<String>,
    Option<String>,
    Option<HashMap<String, u32>>,
    u32,
    Option<JsonValue>,
    Option<String>,
);

#[derive(Clone, Copy)]
enum DropReason {
    Depth,
    Size,
    Leaf,
}

#[derive(Clone, Copy)]
enum Owner {
    Parent(u32),
    Dropped(DropReason),
}

struct Frame {
    owner: Owner,
    remaining: u32,
    depth: usize,
}

impl Snapshot {
    pub fn empty(generation: u64) -> Self {
        Self {
            generation,
            event_seq: 0,
            nodes: vec![Node::div()],
            styles: Vec::new(),
            key_handlers: Vec::new(),
            stats: SnapshotStats {
                nodes: 1,
                ..SnapshotStats::default()
            },
        }
    }

    pub fn root(&self) -> Option<&Node> {
        self.nodes.first()
    }

    pub fn style(&self, node: &Node) -> Option<&Arc<CompiledStyle>> {
        self.styles.get(node.style? as usize)
    }

    pub fn from_wire(json: &str, cache: &mut StyleCache, max_nodes: usize) -> Result<Self, String> {
        if json.len() > MAX_WIRE_BYTES {
            return Err(format!(
                "the view produced a {} byte tree, over the {MAX_WIRE_BYTES} byte limit",
                json.len()
            ));
        }
        let wire: Wire = serde_json::from_str(json)
            .map_err(|error| format!("the view produced an unreadable tree: {error}"))?;
        Ok(Self::build(wire, cache, max_nodes.min(MAX_NODES)))
    }

    fn build(wire: Wire, cache: &mut StyleCache, max_nodes: usize) -> Self {
        let mut nodes: Vec<Node> = Vec::with_capacity(wire.n.len().min(max_nodes));
        let mut styles: Vec<Arc<CompiledStyle>> = Vec::new();
        let mut style_index: HashMap<usize, u32> = HashMap::new();
        let mut key_handlers = Vec::new();
        let mut stats = SnapshotStats::default();
        let mut frames: Vec<Frame> = Vec::new();
        for (position, item) in wire.n.into_iter().enumerate() {
            while frames.last().is_some_and(|frame| frame.remaining == 0) {
                frames.pop();
            }
            let (owner, depth) = match frames.last_mut() {
                Some(frame) => {
                    frame.remaining -= 1;
                    (Some(frame.owner), frame.depth + 1)
                }
                None if position == 0 => (None, 0),
                None => break,
            };
            let WireNode(kind, class, text, handlers, child_count, props, key) = item;
            let parent = match owner {
                Some(Owner::Parent(parent)) => Some(parent),
                Some(Owner::Dropped(reason)) => {
                    count_drop(&mut stats, reason);
                    push_dropped(&mut frames, child_count, depth, reason);
                    continue;
                }
                None => None,
            };
            let refused = if depth > MAX_DEPTH {
                Some(DropReason::Depth)
            } else if nodes.len() >= max_nodes {
                Some(DropReason::Size)
            } else {
                None
            };
            if let Some(reason) = refused {
                count_drop(&mut stats, reason);
                push_dropped(&mut frames, child_count, depth, reason);
                continue;
            }
            let text = if kind == IMAGE_KIND {
                text.map(|value| clamp_to(value, MAX_IMAGE_SOURCE_BYTES))
            } else {
                text.map(clamp_text)
            };
            let mut node_handlers = Handlers::default();
            let mut events = Vec::new();
            let is_widget = kind == WIDGET_KIND;
            for (name, id) in handlers.into_iter().flatten() {
                if is_widget {
                    events.push((SharedString::from(name), id));
                    continue;
                }
                match name.as_str() {
                    "click" => node_handlers.click = Some(id),
                    "mouseDown" => node_handlers.mouse_down = Some(id),
                    "mouseUp" => node_handlers.mouse_up = Some(id),
                    "mouseMove" => node_handlers.mouse_move = Some(id),
                    "hover" => node_handlers.hover = Some(id),
                    "scroll" => node_handlers.scroll = Some(id),
                    "pinch" => node_handlers.pinch = Some(id),
                    "keyDown" => {
                        node_handlers.key_down = Some(id);
                        key_handlers.push(id);
                    }
                    _ => events.push((SharedString::from(name), id)),
                }
            }
            events.sort_by(|left, right| left.0.cmp(&right.0));
            let node_kind = match kind {
                1 => NodeKind::Text(text.unwrap_or_default()),
                2 => NodeKind::Svg(text.unwrap_or_default()),
                3 => NodeKind::Image(text.unwrap_or_default()),
                WIDGET_KIND => NodeKind::Widget(Arc::new(WidgetNode {
                    name: text.unwrap_or_default(),
                    props: props.unwrap_or(JsonValue::Null),
                    events,
                })),
                5 => NodeKind::Slot(text.unwrap_or_default()),
                _ => NodeKind::Div,
            };
            let style = class
                .filter(|class| !class.trim().is_empty())
                .and_then(|class| {
                    let compiled = cache.get(&class);
                    stats.unknown_classes += compiled.unknown.len() as u32;
                    if compiled.is_empty() {
                        return None;
                    }
                    let pointer = Arc::as_ptr(&compiled) as usize;
                    Some(*style_index.entry(pointer).or_insert_with(|| {
                        styles.push(compiled.clone());
                        (styles.len() - 1) as u32
                    }))
                });
            let index = nodes.len() as u32;
            let accepts_children = matches!(node_kind, NodeKind::Div | NodeKind::Widget(_));
            nodes.push(Node {
                kind: node_kind,
                style,
                handlers: node_handlers,
                key: key.map(clamp_text),
                children: SmallVec::new(),
            });
            if let Some(parent) = parent {
                nodes[parent as usize].children.push(index);
            }
            if child_count > 0 {
                frames.push(Frame {
                    owner: if accepts_children {
                        Owner::Parent(index)
                    } else {
                        Owner::Dropped(DropReason::Leaf)
                    },
                    remaining: child_count,
                    depth,
                });
            }
        }
        if nodes.is_empty() {
            nodes.push(Node::div());
        }
        stats.nodes = nodes.len() as u32;
        Self {
            generation: wire.g,
            event_seq: 0,
            nodes,
            styles,
            key_handlers,
            stats,
        }
    }
}

fn count_drop(stats: &mut SnapshotStats, reason: DropReason) {
    match reason {
        DropReason::Depth => stats.dropped_for_depth += 1,
        DropReason::Size => stats.dropped_for_size += 1,
        DropReason::Leaf => {}
    }
}

fn push_dropped(frames: &mut Vec<Frame>, child_count: u32, depth: usize, reason: DropReason) {
    if child_count > 0 {
        frames.push(Frame {
            owner: Owner::Dropped(reason),
            remaining: child_count,
            depth,
        });
    }
}

fn clamp_to(mut text: String, max_bytes: usize) -> SharedString {
    if text.len() > max_bytes {
        let mut cut = max_bytes;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    SharedString::from(text)
}

fn clamp_text(text: String) -> SharedString {
    clamp_to(text, MAX_TEXT_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::ThemePalette;

    fn cache() -> StyleCache {
        StyleCache::new(Arc::new(ThemePalette::dark()))
    }

    #[test]
    fn preorder_wire_builds_the_tree_and_dedupes_styles() {
        let json = r#"{"g":3,"n":[
            [0,"flex p-2",null,{"click":0},2,null,null],
            [1,null,"hello",null,0,null,null],
            [0,"flex p-2",null,{"keyDown":1,"change":2},1,null,"k"],
            [4,null,"TextInput",{"change":3},0,{"value":"x"},null]
        ]}"#;
        let snapshot = Snapshot::from_wire(json, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(snapshot.generation, 3);
        assert_eq!(snapshot.nodes.len(), 4);
        assert_eq!(snapshot.nodes[0].children.as_slice(), &[1, 2]);
        assert_eq!(snapshot.nodes[2].children.as_slice(), &[3]);
        assert_eq!(snapshot.styles.len(), 1);
        assert_eq!(snapshot.nodes[0].style, snapshot.nodes[2].style);
        assert_eq!(snapshot.key_handlers, vec![1]);
        let NodeKind::Widget(widget) = &snapshot.nodes[3].kind else {
            panic!("widget node expected");
        };
        assert_eq!(widget.events[0].0.as_ref(), "change");
    }

    #[test]
    fn widget_nodes_keep_every_handler_as_a_widget_event() {
        let json = r#"{"g":1,"n":[
            [0,null,null,{"keyDown":0},1,null,null],
            [4,null,"TextInput",{"click":1,"hover":2,"scroll":3,"keyDown":4,"change":5},0,null,null]
        ]}"#;
        let snapshot = Snapshot::from_wire(json, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(snapshot.key_handlers, vec![0]);
        let widget = &snapshot.nodes[1];
        assert_eq!(widget.handlers, Handlers::default());
        let NodeKind::Widget(widget) = &widget.kind else {
            panic!("widget node expected");
        };
        let events: Vec<(&str, HandlerId)> = widget
            .events
            .iter()
            .map(|(name, id)| (name.as_ref(), *id))
            .collect();
        assert_eq!(
            events,
            vec![
                ("change", 5),
                ("click", 1),
                ("hover", 2),
                ("keyDown", 4),
                ("scroll", 3)
            ]
        );
    }

    #[test]
    fn extreme_depth_is_clamped_without_recursion() {
        let depth = 10_000;
        let mut items = Vec::with_capacity(depth);
        for index in 0..depth {
            let children = if index + 1 == depth { 0 } else { 1 };
            items.push(format!("[0,null,null,null,{children},null,null]"));
        }
        let json = format!("{{\"g\":1,\"n\":[{}]}}", items.join(","));
        let snapshot = Snapshot::from_wire(&json, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(snapshot.nodes.len(), MAX_DEPTH + 1);
        assert_eq!(
            snapshot.stats.dropped_for_depth as usize,
            depth - MAX_DEPTH - 1
        );
    }

    #[test]
    fn lying_child_counts_and_garbage_never_panic() {
        let json = r#"{"g":1,"n":[[0,null,null,null,4294967295,null,null],[1,null,"a",null,7,null,null],[9,null,null,null,0,null,null]]}"#;
        let snapshot = Snapshot::from_wire(json, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(snapshot.nodes.len(), 2);
        assert!(Snapshot::from_wire("{}", &mut cache(), MAX_NODES).is_err());
        assert!(Snapshot::from_wire("not json", &mut cache(), MAX_NODES).is_err());
        let empty = Snapshot::from_wire(r#"{"g":0,"n":[]}"#, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(empty.nodes.len(), 1);
    }

    #[test]
    fn wires_over_the_byte_budget_are_refused_before_parsing() {
        let text = "x".repeat(MAX_WIRE_BYTES);
        let json = format!(r#"{{"g":1,"n":[[1,null,"{text}",null,0,null,null]]}}"#);
        assert!(json.len() > MAX_WIRE_BYTES);
        let error = Snapshot::from_wire(&json, &mut cache(), MAX_NODES).unwrap_err();
        assert!(error.contains("byte limit"), "{error}");
        let garbage = "[".repeat(MAX_WIRE_BYTES + 1);
        let error = Snapshot::from_wire(&garbage, &mut cache(), MAX_NODES).unwrap_err();
        assert!(error.contains("byte limit"), "{error}");
        let room = MAX_WIRE_BYTES - 64;
        let fits = format!(
            r#"{{"g":1,"n":[[1,null,"{}",null,0,null,null]]}}"#,
            "y".repeat(room)
        );
        assert!(fits.len() <= MAX_WIRE_BYTES);
        let snapshot = Snapshot::from_wire(&fits, &mut cache(), MAX_NODES).unwrap();
        assert_eq!(snapshot.nodes.len(), 1);
    }

    #[test]
    fn node_budget_drops_the_overflow() {
        let mut items = vec!["[0,null,null,null,100,null,null]".to_owned()];
        items.extend((0..100).map(|_| "[1,null,\"x\",null,0,null,null]".to_owned()));
        let json = format!("{{\"g\":1,\"n\":[{}]}}", items.join(","));
        let snapshot = Snapshot::from_wire(&json, &mut cache(), 10).unwrap();
        assert_eq!(snapshot.nodes.len(), 10);
        assert_eq!(snapshot.stats.dropped_for_size, 91);
    }

    #[test]
    fn inline_image_sources_over_text_cap_survive_snapshot_build() {
        let payload = "A".repeat(MAX_TEXT_BYTES + 4096);
        let src = format!("data:image/png;base64,{payload}");
        let json = format!(r#"{{"g":1,"n":[[3,null,"{src}",null,0,null,null]]}}"#);
        let snapshot = Snapshot::from_wire(&json, &mut cache(), MAX_NODES).unwrap();
        let NodeKind::Image(stored) = &snapshot.nodes[0].kind else {
            panic!("image node expected");
        };
        assert_eq!(stored.as_ref(), src.as_str());
        assert!(crate::materialize::resolve_image_source(stored).is_some());
    }
}
