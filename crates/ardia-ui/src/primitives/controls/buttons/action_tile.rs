use super::*;
use crate::primitives::tokens::{line_height, type_size};

pub const ACTION_TILE_CAPTION_RISE: f32 = 1.0;
pub const ACTION_TILE_GROUP: &str = "action-tile";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileLift {
    pub hover: f32,
    pub pressed: f32,
}

pub const CARD_LIFT: TileLift = TileLift {
    hover: 1.02,
    pressed: 0.98,
};

impl TileLift {
    pub fn target(self, hovered: bool, pressed: bool) -> f32 {
        if pressed {
            self.pressed
        } else if hovered {
            self.hover
        } else {
            1.0
        }
    }
}

struct LiftState {
    target: f32,
    spring: crate::primitives::hover_fill::ScaleSpring,
}

fn lift_scale(
    id: &ElementId,
    lift: TileLift,
    shown: Interaction,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    use crate::primitives::hover_fill::{ScaleSpring, press_motion};
    if cx.reduce_motion() {
        return 1.0;
    }
    let key = ElementId::NamedChild(Arc::new(id.clone()), "lift".into());
    let state = window.use_keyed_state(key, cx, |_, _| LiftState {
        target: 1.0,
        spring: ScaleSpring::at(1.0),
    });
    let target = lift.target(shown.hovered, shown.pressed);
    let now = crate::sidebar::motion_clock::now();
    let (value, moving) = state.update(cx, |state, _| {
        if state.target != target {
            state.target = target;
            state.spring.start(
                target,
                crate::primitives::tokens::SNAPPY,
                press_motion::STILL_REST,
                false,
                now,
            );
        }
        (state.spring.value(now), state.spring.running(now))
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTileSize {
    Action,
    Compact,
    Stacked,
}

impl ActionTileSize {
    pub const fn height(self) -> f32 {
        match self {
            ActionTileSize::Action => 34.0,
            ActionTileSize::Compact => 32.0,
            ActionTileSize::Stacked => 44.0,
        }
    }

    pub fn corner(self) -> f32 {
        match self {
            ActionTileSize::Stacked => radius::pinned(),
            ActionTileSize::Action | ActionTileSize::Compact => radius::control(),
        }
        .min(radius::capsule(self.height()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTileLabel {
    Hidden,
    Inline,
    Below,
}

impl ActionTileLabel {
    pub const fn glyph(self, size: ActionTileSize) -> (f32, f32, SymbolWeight) {
        match (self, size) {
            (ActionTileLabel::Inline, _) => (11.0, 14.0, SymbolWeight::Medium),
            (ActionTileLabel::Below, _) | (_, ActionTileSize::Stacked) => {
                (13.0, 16.0, SymbolWeight::Regular)
            }
            (ActionTileLabel::Hidden, ActionTileSize::Action) => {
                (15.0, 22.0, SymbolWeight::Regular)
            }
            (ActionTileLabel::Hidden, ActionTileSize::Compact) => {
                (14.0, 20.0, SymbolWeight::Regular)
            }
        }
    }
}

pub enum TileGlyph {
    Icon(Icon),
    Named(SharedString),
    Symbol(Arc<dyn crate::host::UiHost>, SharedString),
    Content(AnyElement),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionTileLook {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub glyph: Hsla,
    pub label: Hsla,
    pub outline: Option<Hsla>,
}

pub fn action_tile_look(p: &Palette, state: ActionTileState, ink: Option<Hsla>) -> ActionTileLook {
    let wash = push_look(p, ButtonKind::Plain);
    let rest = wash.rest.unwrap_or(p.prompt_fill);
    let pressed = wash.pressed.unwrap_or(p.prompt_fill_pressed);
    let glyph = match (ink, state.selected) {
        (Some(ink), _) => ink,
        (None, Some(true)) => p.accent,
        (None, _) => p.icon,
    };
    ActionTileLook {
        rest: if state.open { pressed } else { rest },
        hover: wash.hover.unwrap_or(p.prompt_fill_hover),
        pressed,
        glyph,
        label: ink.unwrap_or(p.text),
        outline: state.outlined.then_some(p.group_border),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionTileState {
    pub open: bool,
    pub selected: Option<bool>,
    pub outlined: bool,
}

#[derive(IntoElement)]
pub struct ActionTile {
    id: ElementId,
    label: SharedString,
    accessible_name: Option<SharedString>,
    form: ActionTileLabel,
    size: ActionTileSize,
    glyph: Option<TileGlyph>,
    state: ActionTileState,
    ink: Option<Hsla>,
    tip: Option<SharedString>,
    selector: Option<SharedString>,
    card: Option<TileCard>,
    glass: Option<Look>,
    sample: Option<MaterialSample>,
    p: Palette,
    on_click: Option<ClickHandler>,
    on_context_menu: Option<ClickHandler>,
}

struct MaterialSample {
    width: f32,
    corner: f32,
    layer: AnyElement,
}

struct TileCard {
    layout: HoverCardLayout,
    width: f32,
    height: f32,
    lift: Option<TileLift>,
    leaving: Option<(f32, f32)>,
    children: Vec<AnyElement>,
}

impl ActionTile {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Self {
        let label = crate::i18n::shared(label.into());
        ActionTile {
            id: id.into(),
            tip: Some(label.clone()),
            label,
            accessible_name: None,
            form: ActionTileLabel::Hidden,
            size: ActionTileSize::Action,
            glyph: None,
            state: ActionTileState::default(),
            ink: None,
            selector: None,
            card: None,
            glass: None,
            sample: None,
            p: *p,
            on_click: None,
            on_context_menu: None,
        }
    }

    pub fn card(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        layout: HoverCardLayout,
        (width, height): (f32, f32),
        p: &Palette,
    ) -> Self {
        let mut tile = ActionTile::new(id, label, p);
        tile.tip = None;
        tile.card = Some(TileCard {
            layout,
            width,
            height,
            lift: None,
            leaving: None,
            children: Vec::new(),
        });
        tile
    }

    pub fn lift(mut self, lift: TileLift) -> Self {
        if let Some(card) = self.card.as_mut() {
            card.lift = Some(lift);
        }
        self
    }

    pub fn leaving(mut self, scale: f32, opacity: f32) -> Self {
        if let Some(card) = self.card.as_mut() {
            card.leaving = Some((scale, opacity));
        }
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        if let Some(card) = self.card.as_mut() {
            card.children.push(child.into_any_element());
        }
        self
    }

    pub fn inline(mut self) -> Self {
        self.form = ActionTileLabel::Inline;
        self.tip = None;
        self
    }

    pub fn stacked(mut self) -> Self {
        self.form = ActionTileLabel::Below;
        self.size = ActionTileSize::Stacked;
        self.tip = None;
        self
    }

    pub fn size(mut self, size: ActionTileSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, glyph: Icon) -> Self {
        self.glyph = Some(TileGlyph::Icon(glyph));
        self
    }

    pub fn symbol_name(mut self, name: impl Into<SharedString>) -> Self {
        self.glyph = Some(TileGlyph::Named(name.into()));
        self
    }

    pub fn symbol(
        mut self,
        host: Arc<dyn crate::host::UiHost>,
        name: impl Into<SharedString>,
    ) -> Self {
        self.glyph = Some(TileGlyph::Symbol(host, name.into()));
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.glyph = Some(TileGlyph::Content(content.into_any_element()));
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.state.open = open;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.state.selected = Some(selected);
        self
    }

    pub fn outlined(mut self) -> Self {
        self.state.outlined = true;
        self
    }

    pub fn glass(mut self, look: &Look) -> Self {
        self.glass = look.glass.then(|| look.clone());
        self
    }

    #[cfg(any(debug_assertions, feature = "preview"))]
    pub(crate) fn material_sample(mut self, width: f32, corner: f32, layer: AnyElement) -> Self {
        self.size = ActionTileSize::Stacked;
        self.sample = Some(MaterialSample {
            width,
            corner,
            layer,
        });
        self
    }

    pub fn ink(mut self, ink: Option<Hsla>) -> Self {
        self.ink = ink;
        self
    }

    pub fn tooltip(mut self, text: Option<SharedString>) -> Self {
        self.tip = text.map(crate::i18n::shared);
        self
    }

    pub fn accessible_name(mut self, name: impl Into<SharedString>) -> Self {
        self.accessible_name = Some(crate::i18n::shared(name.into()));
        self
    }

    pub fn selector(mut self, name: impl Into<SharedString>) -> Self {
        self.selector = Some(name.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn on_context_menu(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(handler));
        self
    }

    pub fn look(&self) -> ActionTileLook {
        action_tile_look(&self.p, self.state, self.ink)
    }

    fn draw_glyph(&self, glyph: TileGlyph, ink: Hsla) -> AnyElement {
        let (side, frame, weight) = self.form.glyph(self.size);
        let framed = |child: AnyElement| {
            div()
                .flex_none()
                .size(px(frame))
                .flex()
                .items_center()
                .justify_center()
                .child(child)
                .into_any_element()
        };
        match glyph {
            TileGlyph::Icon(glyph) => {
                framed(icon(glyph, side, ink).weight(weight).into_any_element())
            }
            TileGlyph::Named(name) => framed(
                match Icon::from_symbol(&name) {
                    Some(glyph) => icon(glyph, side, ink),
                    None => crate::primitives::icons::symbol_icon(name, Icon::Globe, side, ink),
                }
                .weight(weight)
                .into_any_element(),
            ),
            TileGlyph::Symbol(host, name) => {
                crate::icon_picker::symbols::symbol(host.as_ref(), &name, side, frame, weight, ink)
            }
            TileGlyph::Content(content) => content,
        }
    }

    fn caption(&self, look: &ActionTileLook) -> Option<Div> {
        let text = self.label.clone();
        match self.form {
            ActionTileLabel::Hidden => None,
            ActionTileLabel::Inline => Some(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_size::small()))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.label)
                    .child(text),
            ),
            ActionTileLabel::Below => Some(
                div()
                    .relative()
                    .top(px(-ACTION_TILE_CAPTION_RISE))
                    .text_size(px(type_size::tiny()))
                    .line_height(px(line_height::tiny()))
                    .text_color(look.label)
                    .whitespace_nowrap()
                    .child(text),
            ),
        }
    }
}

impl ActionTile {
    fn render_card(mut self, card: TileCard, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let p = self.p;
        let corner = radius::card();
        let handler = self.on_click.take();
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id.clone(),
            None,
            handler.is_some(),
            window,
            cx,
            |hovered, pressed| hovered || pressed,
            true,
        );
        let lifted = card
            .lift
            .map(|lift| lift_scale(&self.id, lift, shown, window, cx));
        let (scale, opacity) = match card.leaving {
            Some(leaving) => leaving,
            None => (lifted.unwrap_or(1.0), 1.0),
        };
        let interactive_tile = handler.is_some();
        let name = self
            .accessible_name
            .take()
            .unwrap_or_else(|| self.label.clone());
        let base = clicks(element, handler, Some(name))
            .when_some(self.selector.take(), |this, name| {
                this.debug_selector(move || name.to_string())
            })
            .group(ACTION_TILE_GROUP);
        hover_card_frame(base, &p, card.layout, scale, opacity)
            .w(px(card.width))
            .h(px(card.height))
            .when(interactive_tile, |this| this.cursor_pointer())
            .children(card.children)
            .when(focused, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            })
    }
}

impl RenderOnce for ActionTile {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(card) = self.card.take() {
            return self.render_card(card, window, cx);
        }
        let look = self.look();
        let p = self.p;
        let sample = self.sample.take();
        let corner = sample
            .as_ref()
            .map_or_else(|| self.size.corner(), |s| s.corner);
        let sample_width = sample.as_ref().map(|s| s.width);
        let form = self.form;
        let handler = self.on_click.take();
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id.clone(),
            None,
            handler.is_some(),
            window,
            cx,
            |hovered, pressed| hovered || pressed,
            true,
        );
        let swap = if shown.pressed {
            look.pressed
        } else {
            look.hover
        };
        let glass = self.glass.take();
        let outline = glass
            .as_ref()
            .map(Look::surface)
            .filter(|surface| !surface.dark)
            .map(|surface| (surface.p.pinned_resting_stroke, BORDER_WIDTH))
            .or_else(|| look.outline.map(|color| (color, hairline::PANEL)));
        let layers = if sample.is_some() {
            Vec::new()
        } else if let Some(look) = glass.as_ref() {
            vec![crate::primitives::glass_states::stateful_glass(
                look,
                corner,
                crate::primitives::glass_states::GlassStates::TILE,
                crate::primitives::glass_states::GlassBacking::Native,
            )]
        } else if handler.is_some() {
            hover_swap(shown, look.rest, swap, corner)
        } else {
            vec![fill_layer(look.rest, corner)]
        };
        let glyph = self
            .glyph
            .take()
            .map(|glyph| self.draw_glyph(glyph, look.glyph));
        let caption = self.caption(&look);
        let context_menu = self.on_context_menu.take();
        let interactive_tile = handler.is_some();
        let name = self
            .accessible_name
            .take()
            .unwrap_or_else(|| self.label.clone());
        clicks(element, handler, Some(name))
            .when_some(self.state.selected, |this, selected| {
                this.aria_selected(selected)
            })
            .when(self.state.open, |this| this.aria_expanded(true))
            .when_some(self.selector.take(), |this, name| {
                this.debug_selector(move || name.to_string())
            })
            .relative()
            .h(px(self.size.height()))
            .when_some(sample_width, |this, width| {
                this.flex_none()
                    .w(px(width))
                    .rounded(px(corner))
                    .continuous_corners()
            })
            .when(
                sample_width.is_none() && form != ActionTileLabel::Inline,
                |this| this.w_full().min_w_0(),
            )
            .when(form == ActionTileLabel::Inline, |this| {
                this.flex_none().px(px(space::M))
            })
            .flex()
            .when(form == ActionTileLabel::Below, |this| {
                this.flex_col().gap(px(space::XS))
            })
            .items_center()
            .justify_center()
            .when(form == ActionTileLabel::Inline, |this| {
                this.gap(px(space::XS))
            })
            .when(interactive_tile, |this| this.cursor_pointer())
            .when(glass.is_some() || sample.is_some(), |this| {
                this.group(GLASS_CONTROL_GROUP)
            })
            .when_some(sample, |this, material| this.child(material.layer))
            .children(layers)
            .when_some(outline, |this, (color, width)| {
                this.child(border_layer(color, width, corner))
            })
            .when_some(glyph, |this, glyph| {
                this.child(div().relative().flex().child(glyph))
            })
            .when_some(caption, |this, caption| this.child(caption))
            .when_some(context_menu, |this, handler| {
                this.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let click = ClickEvent::Mouse(gpui::MouseClickEvent {
                        down: event.clone(),
                        up: gpui::MouseUpEvent {
                            button: event.button,
                            position: event.position,
                            modifiers: event.modifiers,
                            click_count: event.click_count,
                        },
                    });
                    handler(&click, window, cx);
                })
            })
            .when_some(self.tip.take(), |this, text| {
                this.tooltip(tooltip(text, &p))
            })
            .when(focused, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            })
    }
}
