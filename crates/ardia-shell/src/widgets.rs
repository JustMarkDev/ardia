use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{AnyElement, App, ElementId, SharedString, Window};
use serde_json::Value as JsonValue;

use crate::engine::{HandlerId, ViewId};
use crate::host_module::is_identifier;
use crate::runtime::{Coalesce, EventSink};
use crate::style::{CompiledStyle, ThemePalette};

pub const STANDARD_WIDGETS: &[&str] = &[
    "TextInput",
    "LiquidGlass",
    "VirtualList",
    "ScrollView",
    "Icon",
    "Markdown",
    "TabViewport",
    "TabThumbnail",
    "NativeSlot",
    "DockArea",
    "WebView",
    "Canvas",
    "Favicon",
    "Modal",
    "Animated",
    "PinnedTile",
    "TabRow",
    "StripTab",
    "PinnedFolder",
    "TabGroup",
    "TabHoverCard",
];

#[derive(Clone)]
pub struct WidgetEmitter {
    sink: EventSink,
    generation: u64,
    event_seq: u64,
    events: Arc<[(SharedString, HandlerId)]>,
}

impl WidgetEmitter {
    pub(crate) fn new(
        sink: EventSink,
        generation: u64,
        event_seq: u64,
        events: &[(SharedString, HandlerId)],
    ) -> Self {
        Self {
            sink,
            generation,
            event_seq,
            events: events.into(),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn event_seq(&self) -> u64 {
        self.event_seq
    }

    pub fn listens(&self, event: &str) -> bool {
        self.events.iter().any(|(name, _)| name.as_ref() == event)
    }

    pub fn emit(&self, event: &str, payload: &JsonValue) -> bool {
        self.emit_seq(event, payload).is_some()
    }

    pub fn emit_seq(&self, event: &str, payload: &JsonValue) -> Option<u64> {
        self.post(event, payload, Coalesce::Never)
    }

    pub(crate) fn post(&self, event: &str, payload: &JsonValue, mode: Coalesce) -> Option<u64> {
        let (_, handler) = self
            .events
            .iter()
            .find(|(name, _)| name.as_ref() == event)?;
        self.sink.post(self.generation, *handler, payload, mode)
    }
}

pub struct WidgetContext<'a> {
    pub view: ViewId,
    pub id: ElementId,
    pub props: &'a JsonValue,
    pub style: Option<&'a CompiledStyle>,
    pub palette: &'a ThemePalette,
    pub emitter: WidgetEmitter,
    pub children: Vec<AnyElement>,
    pub image_loader: Option<&'a crate::materialize::ImageLoader>,
}

impl WidgetContext<'_> {
    pub fn prop_str(&self, name: &str) -> Option<&str> {
        self.props.get(name)?.as_str()
    }

    pub fn prop_f64(&self, name: &str) -> Option<f64> {
        self.props
            .get(name)?
            .as_f64()
            .filter(|value| value.is_finite())
    }

    pub fn prop_bool(&self, name: &str) -> Option<bool> {
        self.props.get(name)?.as_bool()
    }
}

pub trait NativeWidget: Send + Sync + 'static {
    fn props_type(&self) -> &str {
        "Record<string, unknown>"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[]
    }

    fn doc(&self) -> Option<&str> {
        None
    }

    fn accepts_children(&self) -> bool {
        false
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement;
}

#[derive(Default, Clone)]
pub struct NativeWidgetRegistry {
    widgets: BTreeMap<SharedString, Arc<dyn NativeWidget>>,
    slots: BTreeMap<SharedString, Arc<dyn NativeWidget>>,
}

impl NativeWidgetRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, name: &str, widget: Arc<dyn NativeWidget>) -> Result<(), String> {
        let starts_upper = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
        if !is_identifier(name) || !starts_upper {
            return Err(format!(
                "widget name {name:?} must be a capitalised JavaScript identifier"
            ));
        }
        if self.widgets.contains_key(name) {
            return Err(format!("widget {name:?} is registered twice"));
        }
        self.widgets
            .insert(SharedString::from(name.to_owned()), widget);
        Ok(())
    }

    pub fn with(mut self, name: &str, widget: Arc<dyn NativeWidget>) -> Result<Self, String> {
        self.register(name, widget)?;
        Ok(self)
    }

    pub fn register_slot(
        &mut self,
        name: &str,
        content: Arc<dyn NativeWidget>,
    ) -> Result<(), String> {
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_whitespace) {
            return Err(format!("slot name {name:?} is not valid"));
        }
        self.slots
            .insert(SharedString::from(name.to_owned()), content);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn NativeWidget>> {
        self.widgets.get(name)
    }

    pub fn slot(&self, name: &str) -> Option<&Arc<dyn NativeWidget>> {
        self.slots.get(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.widgets.keys().map(|name| name.as_ref())
    }

    pub fn slot_names(&self) -> impl Iterator<Item = &str> {
        self.slots.keys().map(|name| name.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Arc<dyn NativeWidget>)> {
        self.widgets
            .iter()
            .map(|(name, widget)| (name.as_ref(), widget))
    }
}
