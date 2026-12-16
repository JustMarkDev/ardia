use std::{
    hash::{Hash, Hasher},
    iter, mem,
    ops::Range,
};

use crate::{
    AbsoluteLength, App, Background, BackgroundTag, BorderStyle, Bounds, ContentMask, Corners,
    CornersRefinement, CursorStyle, DefiniteLength, DevicePixels, Edges, EdgesRefinement, Font,
    FontFallbacks, FontFeatures, FontStyle, FontWeight, GridLocation, Hsla, Length, Pixels, Point,
    PointRefinement, Rgba, SharedString, Size, SizeRefinement, Styled, TextRun, Window, black, phi,
    point, px, quad, rems, size,
};
use collections::HashSet;
use refineable::Refineable;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Use this struct for interfacing with the 'debug_below' styling from your own elements.
/// If a parent element has this style set on it, then this struct will be set as a global in
/// GPUI.
#[cfg(debug_assertions)]
pub struct DebugBelow;

#[cfg(debug_assertions)]
impl crate::Global for DebugBelow {}

/// How to fit the image into the bounds of the element.
pub enum ObjectFit {
    /// The image will be stretched to fill the bounds of the element.
    Fill,
    /// The image will be scaled to fit within the bounds of the element.
    Contain,
    /// The image will be scaled to cover the bounds of the element.
    Cover,
    /// The image will be scaled down to fit within the bounds of the element.
    ScaleDown,
    /// The image will maintain its original size.
    None,
}

impl ObjectFit {
    /// Get the bounds of the image within the given bounds.
    pub fn get_bounds(
        &self,
        bounds: Bounds<Pixels>,
        image_size: Size<DevicePixels>,
    ) -> Bounds<Pixels> {
        let image_size = image_size.map(|dimension| Pixels::from(u32::from(dimension)));
        let image_ratio = image_size.width / image_size.height;
        let bounds_ratio = bounds.size.width / bounds.size.height;

        match self {
            ObjectFit::Fill => bounds,
            ObjectFit::Contain => {
                let new_size = if bounds_ratio > image_ratio {
                    size(
                        image_size.width * (bounds.size.height / image_size.height),
                        bounds.size.height,
                    )
                } else {
                    size(
                        bounds.size.width,
                        image_size.height * (bounds.size.width / image_size.width),
                    )
                };

                Bounds {
                    origin: point(
                        bounds.origin.x + (bounds.size.width - new_size.width) / 2.0,
                        bounds.origin.y + (bounds.size.height - new_size.height) / 2.0,
                    ),
                    size: new_size,
                }
            }
            ObjectFit::ScaleDown => {
                // Check if the image is larger than the bounds in either dimension.
                if image_size.width > bounds.size.width || image_size.height > bounds.size.height {
                    // If the image is larger, use the same logic as Contain to scale it down.
                    let new_size = if bounds_ratio > image_ratio {
                        size(
                            image_size.width * (bounds.size.height / image_size.height),
                            bounds.size.height,
                        )
                    } else {
                        size(
                            bounds.size.width,
                            image_size.height * (bounds.size.width / image_size.width),
                        )
                    };

                    Bounds {
                        origin: point(
                            bounds.origin.x + (bounds.size.width - new_size.width) / 2.0,
                            bounds.origin.y + (bounds.size.height - new_size.height) / 2.0,
                        ),
                        size: new_size,
                    }
                } else {
                    // If the image is smaller than or equal to the container, display it at its original size,
                    // centered within the container.
                    let original_size = size(image_size.width, image_size.height);
                    Bounds {
                        origin: point(
                            bounds.origin.x + (bounds.size.width - original_size.width) / 2.0,
                            bounds.origin.y + (bounds.size.height - original_size.height) / 2.0,
                        ),
                        size: original_size,
                    }
                }
            }
            ObjectFit::Cover => {
                let new_size = if bounds_ratio > image_ratio {
                    size(
                        bounds.size.width,
                        image_size.height * (bounds.size.width / image_size.width),
                    )
                } else {
                    size(
                        image_size.width * (bounds.size.height / image_size.height),
                        bounds.size.height,
                    )
                };

                Bounds {
                    origin: point(
                        bounds.origin.x + (bounds.size.width - new_size.width) / 2.0,
                        bounds.origin.y + (bounds.size.height - new_size.height) / 2.0,
                    ),
                    size: new_size,
                }
            }
            ObjectFit::None => Bounds {
                origin: bounds.origin,
                size: image_size,
            },
        }
    }
}

/// The minimum size of a column or row in a grid layout
#[derive(
    Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Default, JsonSchema, Serialize, Deserialize,
)]
pub enum GridTemplateMinSize {
    /// The column or row size may be 0
    #[default]
    Zero,
    /// The column or row size can be determined by the min content
    MinContent,
    /// The column or row size can be determined by the max content
    MaxContent,
}

/// A simplified representation of the grid-template-* value
#[derive(
    Copy,
    Clone,
    Refineable,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Debug,
    Default,
    JsonSchema,
    Serialize,
    Deserialize,
)]
pub struct GridTemplate {
    /// How this template directive should be repeated
    pub repeat: u16,
    /// The minimum size in the repeat(<>, minmax(_, 1fr)) equation
    pub min_size: GridTemplateMinSize,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GlassSurfaceStyle {
    pub tint: Option<Hsla>,
    pub style: crate::LiquidGlassStyle,
}

/// The CSS styling that can be applied to an element via the `Styled` trait
#[derive(Clone, Debug)]
pub struct Style {
    /// What layout strategy should be used?
    pub display: Display,

    /// Should the element be painted on screen?
    pub visibility: Visibility,

    // Overflow properties
    /// How children overflowing their container should affect layout
    pub overflow: Point<Overflow>,
    /// How much space (in points) should be reserved for the scrollbars of `Overflow::Scroll` and `Overflow::Auto` nodes.
    pub scrollbar_width: AbsoluteLength,
    /// Whether both x and y axis should be scrollable at the same time.
    pub allow_concurrent_scroll: bool,
    /// Whether scrolling should be restricted to the input gesture's axis.
    ///
    /// Pixel-based scroll gestures are locked to their initially dominant axis. The lock may be
    /// released when the gesture changes direction strongly. Touch phases delimit gestures when
    /// available, with a timeout fallback for platforms that only emit moved events.
    ///
    /// This also prevents input from being remapped to another axis. For example, horizontal input
    /// will not scroll a container that only has vertical overflow enabled. Mouse wheel platforms
    /// typically report ordinary wheel input on the Y axis and Shift-modified input on the X axis.
    ///
    /// ## Motivation
    ///
    /// On the web when scrolling with the mouse wheel, scrolling up and down will always scroll the Y axis, even when
    /// the mouse is over a horizontally-scrollable element.
    ///
    /// The only way to scroll horizontally is to hold down `Shift` while scrolling, which then changes the scroll axis
    /// to the X axis.
    ///
    /// Currently, GPUI operates differently from the web in that it will scroll an element in either the X or Y axis
    /// when scrolling with just the mouse wheel. This causes problems when scrolling in a vertical list that contains
    /// horizontally-scrollable elements, as when you get to the horizontally-scrollable elements the scroll will be
    /// hijacked.
    ///
    /// Ideally we would match the web's behavior and not have a need for this, but right now we're adding this opt-in
    /// style property to limit the potential blast radius.
    pub restrict_scroll_to_axis: bool,

    // Position properties
    /// What should the `position` value of this struct use as a base offset?
    pub position: Position,
    /// How should the position of this element be tweaked relative to the layout defined?
    pub inset: Edges<Length>,

    // Size properties
    /// Sets the initial size of the item
    pub size: Size<Length>,
    /// Controls the minimum size of the item
    pub min_size: Size<Length>,
    /// Controls the maximum size of the item
    pub max_size: Size<Length>,
    /// Sets the preferred aspect ratio for the item. The ratio is calculated as width divided by height.
    pub aspect_ratio: Option<f32>,

    // Spacing Properties
    /// How large should the margin be on each side?
    pub margin: Edges<Length>,
    /// How large should the padding be on each side?
    pub padding: Edges<DefiniteLength>,
    /// How large should the border be on each side?
    pub border_widths: Edges<AbsoluteLength>,

    // Alignment properties
    /// How this node's children aligned in the cross/block axis?
    pub align_items: Option<AlignItems>,
    /// How this node should be aligned in the cross/block axis. Falls back to the parents [`AlignItems`] if not set
    pub align_self: Option<AlignSelf>,
    /// How should content contained within this item be aligned in the cross/block axis
    pub align_content: Option<AlignContent>,
    /// How should contained within this item be aligned in the main/inline axis
    pub justify_content: Option<JustifyContent>,
    /// How large should the gaps between items in a flex container be?
    pub gap: Size<DefiniteLength>,

    // Flexbox properties
    /// Which direction does the main axis flow in?
    pub flex_direction: FlexDirection,
    /// Should elements wrap, or stay in a single line?
    pub flex_wrap: FlexWrap,
    /// Sets the initial main axis size of the item
    pub flex_basis: Length,
    /// The relative rate at which this item grows when it is expanding to fill space, 0.0 is the default value, and this value must be positive.
    pub flex_grow: f32,
    /// The relative rate at which this item shrinks when it is contracting to fit into space, 1.0 is the default value, and this value must be positive.
    pub flex_shrink: f32,

    /// The fill color of this element
    pub background: Option<Fill>,

    /// The border color of this element
    pub border_color: Option<Hsla>,

    /// The border style of this element
    pub border_style: BorderStyle,

    /// The radius of the corners of this element
    pub corner_radii: Corners<AbsoluteLength>,

    /// Box shadow of the element
    pub box_shadow: Vec<BoxShadow>,

    /// The text style of this element
    pub text: TextStyleRefinement,

    /// The mouse cursor style shown when the mouse pointer is over an element.
    pub mouse_cursor: Option<CursorStyle>,

    /// The opacity of this element
    pub opacity: Option<f32>,

    #[allow(missing_docs)]
    pub opacity_group: bool,

    #[allow(missing_docs)]
    pub glass_surface: Option<GlassSurfaceStyle>,

    #[allow(missing_docs)]
    pub shadow_outside_only: bool,

    /// How much this element and its children are scaled about the
    /// element's center when drawn and hit-tested, leaving layout as is.
    pub scale: Option<f32>,

    /// How much this element and its children are scaled horizontally and
    /// vertically about the element's center when drawn and hit-tested,
    /// composed with [`Self::scale`] and leaving layout as is. See
    /// [`crate::Window::with_transform_xy`] for how each kind of primitive
    /// stretches.
    pub scale_xy: Option<(f32, f32)>,

    /// How far this element and its children are turned clockwise about the
    /// element's center when drawn, composed after [`Self::scale`] and
    /// leaving layout as is. See [`crate::Window::with_transform`] for what
    /// can turn and how a turned element is hit-tested.
    pub rotation: Option<crate::Radians>,

    /// The grid columns of this element
    /// Roughly equivalent to the Tailwind `grid-cols-<number>`
    pub grid_cols: Option<GridTemplate>,

    /// The row span of this element
    /// Equivalent to the Tailwind `grid-rows-<number>`
    pub grid_rows: Option<GridTemplate>,

    /// The grid location of this element
    pub grid_location: Option<GridLocation>,

    /// Whether to draw a red debugging outline around this element
    #[cfg(debug_assertions)]
    pub debug: bool,

    /// Whether to draw a red debugging outline around this element and all of its conforming children
    #[cfg(debug_assertions)]
    pub debug_below: bool,
}

pub(crate) const STYLE_BIT_DISPLAY: u32 = 1 << 0;
pub(crate) const STYLE_BIT_VISIBILITY: u32 = 1 << 1;
pub(crate) const STYLE_BIT_OVERFLOW: u32 = 1 << 2;
pub(crate) const STYLE_BIT_POSITION: u32 = 1 << 3;
pub(crate) const STYLE_BIT_SIZE: u32 = 1 << 4;
pub(crate) const STYLE_BIT_MIN_MAX_SIZE: u32 = 1 << 5;
pub(crate) const STYLE_BIT_MARGIN: u32 = 1 << 6;
pub(crate) const STYLE_BIT_PADDING: u32 = 1 << 7;
pub(crate) const STYLE_BIT_BORDER: u32 = 1 << 8;
pub(crate) const STYLE_BIT_ALIGN: u32 = 1 << 9;
pub(crate) const STYLE_BIT_GAP: u32 = 1 << 10;
pub(crate) const STYLE_BIT_FLEX: u32 = 1 << 11;
pub(crate) const STYLE_BIT_BACKGROUND: u32 = 1 << 12;
pub(crate) const STYLE_BIT_CORNERS: u32 = 1 << 13;
pub(crate) const STYLE_BIT_SHADOW: u32 = 1 << 14;
pub(crate) const STYLE_BIT_TEXT: u32 = 1 << 15;
pub(crate) const STYLE_BIT_CURSOR: u32 = 1 << 16;
pub(crate) const STYLE_BIT_OPACITY: u32 = 1 << 17;
pub(crate) const STYLE_BIT_TRANSFORM: u32 = 1 << 18;
pub(crate) const STYLE_BIT_GRID: u32 = 1 << 19;
#[cfg(debug_assertions)]
pub(crate) const STYLE_BIT_DEBUG: u32 = 1 << 20;
pub(crate) const STYLE_MASK_ALL: u32 = u32::MAX;

pub(crate) const FAST_BIT_DISPLAY: u32 = 1 << 0;
pub(crate) const FAST_BIT_FLEX_DIR: u32 = 1 << 1;
pub(crate) const FAST_BIT_FLEX_WRAP: u32 = 1 << 2;
pub(crate) const FAST_BIT_ALIGN_ITEMS: u32 = 1 << 3;
pub(crate) const FAST_BIT_JUSTIFY_CONTENT: u32 = 1 << 4;
pub(crate) const FAST_BIT_WIDTH: u32 = 1 << 5;
pub(crate) const FAST_BIT_HEIGHT: u32 = 1 << 6;
pub(crate) const FAST_BIT_PAD_X: u32 = 1 << 7;
pub(crate) const FAST_BIT_PAD_Y: u32 = 1 << 8;
pub(crate) const FAST_BIT_GAP: u32 = 1 << 9;
pub(crate) const FAST_BIT_FLEX_PRESET: u32 = 1 << 10;
pub(crate) const FAST_BIT_OVERFLOW_X: u32 = 1 << 11;
pub(crate) const FAST_BIT_OVERFLOW_Y: u32 = 1 << 12;
pub(crate) const FAST_BIT_BG: u32 = 1 << 13;
pub(crate) const FAST_BIT_CORNER_RADIUS: u32 = 1 << 14;
pub(crate) const FAST_BIT_TEXT_SIZE: u32 = 1 << 15;
pub(crate) const FAST_BIT_HOVER_BG: u32 = 1 << 16;
pub(crate) const FAST_BIT_CORNER_REM: u32 = 1 << 17;
pub(crate) const FAST_BIT_TEXT_REM: u32 = 1 << 18;

const LEN_TAG_AUTO: u16 = 0;
const LEN_TAG_PX: u16 = 1;
const LEN_TAG_REM: u16 = 2;
const LEN_TAG_FRAC: u16 = 3;

const LEN_SHIFT_WIDTH: u32 = 0;
const LEN_SHIFT_HEIGHT: u32 = 2;
const LEN_SHIFT_PAD_X: u32 = 4;
const LEN_SHIFT_PAD_Y: u32 = 6;
const LEN_SHIFT_GAP: u32 = 8;

pub(crate) const FAST_LAYOUT_EXTENDED_BITS: u32 = FAST_BIT_PAD_X
    | FAST_BIT_PAD_Y
    | FAST_BIT_GAP
    | FAST_BIT_FLEX_PRESET
    | FAST_BIT_OVERFLOW_X
    | FAST_BIT_OVERFLOW_Y;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum CompactLen {
    #[default]
    Auto,
    Px(f32),
    Rem(f32),
    Frac(f32),
}

impl CompactLen {
    #[inline(always)]
    pub(crate) fn from_length(length: Length) -> Self {
        match length {
            Length::Auto => Self::Auto,
            Length::Definite(d) => Self::from_definite(d),
        }
    }

    #[inline(always)]
    pub(crate) fn from_definite(length: DefiniteLength) -> Self {
        match length {
            DefiniteLength::Absolute(AbsoluteLength::Pixels(p)) => Self::Px(p.0),
            DefiniteLength::Absolute(AbsoluteLength::Rems(r)) => Self::Rem(r.0),
            DefiniteLength::Fraction(f) => Self::Frac(f),
        }
    }

    #[inline(always)]
    pub(crate) fn to_length(self) -> Length {
        match self {
            Self::Auto => Length::Auto,
            Self::Px(v) => {
                Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(v))))
            }
            Self::Rem(v) => {
                Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Rems(rems(v))))
            }
            Self::Frac(v) => Length::Definite(DefiniteLength::Fraction(v)),
        }
    }

    #[inline(always)]
    pub(crate) fn to_definite(self) -> DefiniteLength {
        match self {
            Self::Auto => DefiniteLength::Absolute(AbsoluteLength::Pixels(px(0.))),
            Self::Px(v) => DefiniteLength::Absolute(AbsoluteLength::Pixels(px(v))),
            Self::Rem(v) => DefiniteLength::Absolute(AbsoluteLength::Rems(rems(v))),
            Self::Frac(v) => DefiniteLength::Fraction(v),
        }
    }

    #[inline(always)]
    fn pack(self) -> (u16, f32) {
        match self {
            Self::Auto => (LEN_TAG_AUTO, 0.0),
            Self::Px(v) => (LEN_TAG_PX, v),
            Self::Rem(v) => (LEN_TAG_REM, v),
            Self::Frac(v) => (LEN_TAG_FRAC, v),
        }
    }

    #[inline(always)]
    fn unpack(tag: u16, val: f32) -> Self {
        match tag & 0b11 {
            LEN_TAG_PX => Self::Px(val),
            LEN_TAG_REM => Self::Rem(val),
            LEN_TAG_FRAC => Self::Frac(val),
            _ => Self::Auto,
        }
    }

    #[inline(always)]
    pub(crate) fn to_absolute(self) -> AbsoluteLength {
        match self {
            Self::Px(v) => AbsoluteLength::Pixels(px(v)),
            Self::Rem(v) => AbsoluteLength::Rems(rems(v)),
            Self::Auto | Self::Frac(_) => AbsoluteLength::Pixels(px(0.)),
        }
    }

    #[inline(always)]
    pub(crate) fn to_pixels(self, rem_size: Pixels) -> Pixels {
        match self {
            Self::Px(v) => px(v),
            Self::Rem(v) => px(v * rem_size.0),
            Self::Auto | Self::Frac(_) => px(0.),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FastFlex(pub(crate) u8);

impl FastFlex {
    pub(crate) const GROW_1: u8 = 1 << 0;
    pub(crate) const SHRINK_0: u8 = 1 << 1;
    pub(crate) const BASIS_ZERO: u8 = 1 << 2;

    #[inline(always)]
    pub(crate) fn set_grow(&mut self, one: bool) {
        if one {
            self.0 |= Self::GROW_1;
        } else {
            self.0 &= !Self::GROW_1;
        }
    }

    #[inline(always)]
    pub(crate) fn set_shrink(&mut self, zero: bool) {
        if zero {
            self.0 |= Self::SHRINK_0;
        } else {
            self.0 &= !Self::SHRINK_0;
        }
    }

    #[inline(always)]
    pub(crate) fn grow(self) -> f32 {
        if self.0 & Self::GROW_1 != 0 { 1.0 } else { 0.0 }
    }

    #[inline(always)]
    pub(crate) fn shrink(self) -> f32 {
        if self.0 & Self::SHRINK_0 != 0 {
            0.0
        } else {
            1.0
        }
    }

    #[inline(always)]
    pub(crate) fn basis(self) -> Length {
        if self.0 & Self::BASIS_ZERO != 0 {
            crate::relative(0.).into()
        } else {
            Length::Auto
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FastLayoutData {
    pub(crate) bits: u32,
    pub(crate) len_tags: u16,
    pub(crate) display: Display,
    pub(crate) flex_direction: FlexDirection,
    pub(crate) flex_wrap: FlexWrap,
    pub(crate) align_items: Option<AlignItems>,
    pub(crate) justify_content: Option<JustifyContent>,
    pub(crate) overflow_x: Overflow,
    pub(crate) overflow_y: Overflow,
    pub(crate) flex_preset: FastFlex,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) pad_x: f32,
    pub(crate) pad_y: f32,
    pub(crate) gap: f32,
}

impl Default for FastLayoutData {
    #[inline(always)]
    fn default() -> Self {
        Self {
            bits: 0,
            len_tags: 0,
            display: Display::Block,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            align_items: None,
            justify_content: None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            flex_preset: FastFlex::default(),
            width: 0.0,
            height: 0.0,
            pad_x: 0.0,
            pad_y: 0.0,
            gap: 0.0,
        }
    }
}

impl FastLayoutData {
    #[inline(always)]
    pub(crate) fn set_width(&mut self, len: CompactLen) {
        let (tag, val) = len.pack();
        self.bits |= FAST_BIT_WIDTH;
        self.len_tags = (self.len_tags & !(0b11 << LEN_SHIFT_WIDTH)) | (tag << LEN_SHIFT_WIDTH);
        self.width = val;
    }

    #[inline(always)]
    pub(crate) fn set_height(&mut self, len: CompactLen) {
        let (tag, val) = len.pack();
        self.bits |= FAST_BIT_HEIGHT;
        self.len_tags = (self.len_tags & !(0b11 << LEN_SHIFT_HEIGHT)) | (tag << LEN_SHIFT_HEIGHT);
        self.height = val;
    }

    #[inline(always)]
    pub(crate) fn set_pad_x(&mut self, len: CompactLen) {
        let (tag, val) = len.pack();
        self.bits |= FAST_BIT_PAD_X;
        self.len_tags = (self.len_tags & !(0b11 << LEN_SHIFT_PAD_X)) | (tag << LEN_SHIFT_PAD_X);
        self.pad_x = val;
    }

    #[inline(always)]
    pub(crate) fn set_pad_y(&mut self, len: CompactLen) {
        let (tag, val) = len.pack();
        self.bits |= FAST_BIT_PAD_Y;
        self.len_tags = (self.len_tags & !(0b11 << LEN_SHIFT_PAD_Y)) | (tag << LEN_SHIFT_PAD_Y);
        self.pad_y = val;
    }

    #[inline(always)]
    pub(crate) fn set_gap(&mut self, len: CompactLen) {
        let (tag, val) = len.pack();
        self.bits |= FAST_BIT_GAP;
        self.len_tags = (self.len_tags & !(0b11 << LEN_SHIFT_GAP)) | (tag << LEN_SHIFT_GAP);
        self.gap = val;
    }

    #[inline(always)]
    pub(crate) fn width_len(&self) -> CompactLen {
        CompactLen::unpack(self.len_tags >> LEN_SHIFT_WIDTH, self.width)
    }

    #[inline(always)]
    pub(crate) fn height_len(&self) -> CompactLen {
        CompactLen::unpack(self.len_tags >> LEN_SHIFT_HEIGHT, self.height)
    }

    #[inline(always)]
    pub(crate) fn pad_x_len(&self) -> CompactLen {
        CompactLen::unpack(self.len_tags >> LEN_SHIFT_PAD_X, self.pad_x)
    }

    #[inline(always)]
    pub(crate) fn pad_y_len(&self) -> CompactLen {
        CompactLen::unpack(self.len_tags >> LEN_SHIFT_PAD_Y, self.pad_y)
    }

    #[inline(always)]
    pub(crate) fn gap_len(&self) -> CompactLen {
        CompactLen::unpack(self.len_tags >> LEN_SHIFT_GAP, self.gap)
    }

    #[inline(always)]
    pub(crate) fn layout_header_u64(&self) -> u64 {
        u64::from_le_bytes([
            self.display as u8,
            self.flex_direction as u8,
            self.flex_wrap as u8,
            self.align_items.map_or(0, |v| v as u8 + 1),
            self.justify_content.map_or(0, |v| v as u8 + 1),
            self.overflow_x as u8,
            self.overflow_y as u8,
            self.flex_preset.0,
        ])
    }

    #[inline(always)]
    pub(crate) fn flex_values(&self) -> (f32, f32, Length) {
        (
            self.flex_preset.grow(),
            self.flex_preset.shrink(),
            self.flex_preset.basis(),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FastDivStyle {
    pub(crate) layout: FastLayoutData,
    pub(crate) corner_radius: f32,
    pub(crate) text_size: f32,
    pub(crate) bg: Hsla,
}

impl Default for FastDivStyle {
    #[inline(always)]
    fn default() -> Self {
        Self {
            layout: FastLayoutData::default(),
            corner_radius: 0.0,
            text_size: 0.0,
            bg: Hsla::default(),
        }
    }
}

impl FastDivStyle {
    #[inline(always)]
    pub(crate) fn set_corner_radius_px(&mut self, v: f32) {
        self.layout.bits = (self.layout.bits | FAST_BIT_CORNER_RADIUS) & !FAST_BIT_CORNER_REM;
        self.corner_radius = v;
    }

    #[inline(always)]
    pub(crate) fn set_corner_radius_rem(&mut self, v: f32) {
        self.layout.bits |= FAST_BIT_CORNER_RADIUS | FAST_BIT_CORNER_REM;
        self.corner_radius = v;
    }

    #[inline(always)]
    pub(crate) fn set_corner_radius(&mut self, len: AbsoluteLength) {
        match len {
            AbsoluteLength::Pixels(p) => self.set_corner_radius_px(p.0),
            AbsoluteLength::Rems(r) => self.set_corner_radius_rem(r.0),
        }
    }

    #[inline(always)]
    pub(crate) fn corner_radius_len(&self) -> CompactLen {
        if self.layout.bits & FAST_BIT_CORNER_REM != 0 {
            CompactLen::Rem(self.corner_radius)
        } else {
            CompactLen::Px(self.corner_radius)
        }
    }

    #[inline(always)]
    pub(crate) fn set_text_size_rem(&mut self, v: f32) {
        self.layout.bits |= FAST_BIT_TEXT_SIZE | FAST_BIT_TEXT_REM;
        self.text_size = v;
    }

    #[inline(always)]
    pub(crate) fn set_text_size(&mut self, len: AbsoluteLength) {
        match len {
            AbsoluteLength::Pixels(p) => {
                self.layout.bits = (self.layout.bits | FAST_BIT_TEXT_SIZE) & !FAST_BIT_TEXT_REM;
                self.text_size = p.0;
            }
            AbsoluteLength::Rems(r) => self.set_text_size_rem(r.0),
        }
    }

    #[inline(always)]
    pub(crate) fn text_size_len(&self) -> CompactLen {
        if self.layout.bits & FAST_BIT_TEXT_REM != 0 {
            CompactLen::Rem(self.text_size)
        } else {
            CompactLen::Px(self.text_size)
        }
    }

    pub(crate) fn flush_to_refinement(&self, out: &mut StyleRefinement) {
        let bits = self.layout.bits;
        if bits == 0 {
            return;
        }
        if bits & FAST_BIT_DISPLAY != 0 {
            out.present |= STYLE_BIT_DISPLAY;
            out.display = Some(self.layout.display);
        }
        if bits & FAST_BIT_FLEX_DIR != 0 {
            out.present |= STYLE_BIT_FLEX;
            out.flex_direction = Some(self.layout.flex_direction);
        }
        if bits & FAST_BIT_FLEX_WRAP != 0 {
            out.present |= STYLE_BIT_FLEX;
            out.flex_wrap = Some(self.layout.flex_wrap);
        }
        if bits & FAST_BIT_ALIGN_ITEMS != 0 {
            out.present |= STYLE_BIT_ALIGN;
            out.align_items = self.layout.align_items;
        }
        if bits & FAST_BIT_JUSTIFY_CONTENT != 0 {
            out.present |= STYLE_BIT_ALIGN;
            out.justify_content = self.layout.justify_content;
        }
        if bits & FAST_BIT_WIDTH != 0 {
            out.present |= STYLE_BIT_SIZE;
            out.size.width = Some(self.layout.width_len().to_length());
        }
        if bits & FAST_BIT_HEIGHT != 0 {
            out.present |= STYLE_BIT_SIZE;
            out.size.height = Some(self.layout.height_len().to_length());
        }
        if bits & FAST_BIT_PAD_X != 0 {
            out.present |= STYLE_BIT_PADDING;
            let v = self.layout.pad_x_len().to_definite();
            out.padding.left = Some(v);
            out.padding.right = Some(v);
        }
        if bits & FAST_BIT_PAD_Y != 0 {
            out.present |= STYLE_BIT_PADDING;
            let v = self.layout.pad_y_len().to_definite();
            out.padding.top = Some(v);
            out.padding.bottom = Some(v);
        }
        if bits & FAST_BIT_GAP != 0 {
            out.present |= STYLE_BIT_GAP;
            let v = self.layout.gap_len().to_definite();
            out.gap.width = Some(v);
            out.gap.height = Some(v);
        }
        if bits & FAST_BIT_FLEX_PRESET != 0 {
            out.present |= STYLE_BIT_FLEX;
            let (grow, shrink, basis) = self.layout.flex_values();
            out.flex_grow = Some(grow);
            out.flex_shrink = Some(shrink);
            out.flex_basis = Some(basis);
        }
        if bits & FAST_BIT_OVERFLOW_X != 0 {
            out.present |= STYLE_BIT_OVERFLOW;
            out.overflow.x = Some(self.layout.overflow_x);
        }
        if bits & FAST_BIT_OVERFLOW_Y != 0 {
            out.present |= STYLE_BIT_OVERFLOW;
            out.overflow.y = Some(self.layout.overflow_y);
        }
        if bits & FAST_BIT_BG != 0 {
            out.present |= STYLE_BIT_BACKGROUND;
            out.background = Some(Fill::Color(self.bg.into()));
        }
        if bits & FAST_BIT_CORNER_RADIUS != 0 {
            out.present |= STYLE_BIT_CORNERS;
            let r = self.corner_radius_len().to_absolute();
            out.corner_radii.top_left = Some(r);
            out.corner_radii.top_right = Some(r);
            out.corner_radii.bottom_left = Some(r);
            out.corner_radii.bottom_right = Some(r);
        }
        if bits & FAST_BIT_TEXT_SIZE != 0 {
            out.present |= STYLE_BIT_TEXT;
            out.text.font_size = Some(self.text_size_len().to_absolute());
        }
    }

    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_style(&self) -> Style {
        let mut style = Style::default();
        let bits = self.layout.bits;
        if bits == 0 {
            return style;
        }
        if bits & FAST_BIT_DISPLAY != 0 {
            style.display = self.layout.display;
        }
        if bits & FAST_BIT_FLEX_DIR != 0 {
            style.flex_direction = self.layout.flex_direction;
        }
        if bits & FAST_BIT_FLEX_WRAP != 0 {
            style.flex_wrap = self.layout.flex_wrap;
        }
        if bits & FAST_BIT_ALIGN_ITEMS != 0 {
            style.align_items = self.layout.align_items;
        }
        if bits & FAST_BIT_JUSTIFY_CONTENT != 0 {
            style.justify_content = self.layout.justify_content;
        }
        if bits & FAST_BIT_WIDTH != 0 {
            style.size.width = self.layout.width_len().to_length();
        }
        if bits & FAST_BIT_HEIGHT != 0 {
            style.size.height = self.layout.height_len().to_length();
        }
        if bits & FAST_BIT_PAD_X != 0 {
            let v = self.layout.pad_x_len().to_definite();
            style.padding.left = v;
            style.padding.right = v;
        }
        if bits & FAST_BIT_PAD_Y != 0 {
            let v = self.layout.pad_y_len().to_definite();
            style.padding.top = v;
            style.padding.bottom = v;
        }
        if bits & FAST_BIT_GAP != 0 {
            let v = self.layout.gap_len().to_definite();
            style.gap.width = v;
            style.gap.height = v;
        }
        if bits & FAST_BIT_FLEX_PRESET != 0 {
            let (grow, shrink, basis) = self.layout.flex_values();
            style.flex_grow = grow;
            style.flex_shrink = shrink;
            style.flex_basis = basis;
        }
        if bits & FAST_BIT_OVERFLOW_X != 0 {
            style.overflow.x = self.layout.overflow_x;
        }
        if bits & FAST_BIT_OVERFLOW_Y != 0 {
            style.overflow.y = self.layout.overflow_y;
        }
        if bits & FAST_BIT_BG != 0 {
            style.background = Some(Fill::Color(self.bg.into()));
        }
        if bits & FAST_BIT_CORNER_RADIUS != 0 {
            let r = self.corner_radius_len().to_absolute();
            style.corner_radii = Corners {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            };
        }
        if bits & FAST_BIT_TEXT_SIZE != 0 {
            style.text.font_size = Some(self.text_size_len().to_absolute());
        }
        style
    }
}

#[allow(missing_docs)]
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct StyleRefinement {
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<Display>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Visibility>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub overflow: PointRefinement<Overflow>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrollbar_width: Option<AbsoluteLength>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_concurrent_scroll: Option<bool>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restrict_scroll_to_axis: Option<bool>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub inset: EdgesRefinement<Length>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub size: SizeRefinement<Length>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub min_size: SizeRefinement<Length>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub max_size: SizeRefinement<Length>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<f32>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub margin: EdgesRefinement<Length>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub padding: EdgesRefinement<DefiniteLength>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub border_widths: EdgesRefinement<AbsoluteLength>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_items: Option<AlignItems>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_self: Option<AlignSelf>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_content: Option<AlignContent>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify_content: Option<JustifyContent>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub gap: SizeRefinement<DefiniteLength>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flex_direction: Option<FlexDirection>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flex_wrap: Option<FlexWrap>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flex_basis: Option<Length>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flex_grow: Option<f32>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flex_shrink: Option<f32>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Fill>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<Hsla>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_style: Option<BorderStyle>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub corner_radii: CornersRefinement<AbsoluteLength>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub box_shadow: Option<Vec<BoxShadow>>,
    #[allow(missing_docs)]
    #[serde(default, skip_serializing_if = "refineable::IsEmpty::is_empty")]
    pub text: TextStyleRefinement,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouse_cursor: Option<CursorStyle>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[allow(missing_docs)]
    pub glass_surface: Option<GlassSurfaceStyle>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity_group: Option<bool>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_outside_only: Option<bool>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_xy: Option<(f32, f32)>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<crate::Radians>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid_cols: Option<GridTemplate>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid_rows: Option<GridTemplate>,
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid_location: Option<GridLocation>,
    #[cfg(debug_assertions)]
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug: Option<bool>,
    #[cfg(debug_assertions)]
    #[allow(missing_docs)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_below: Option<bool>,
    #[serde(skip, default = "StyleRefinement::untracked_mask")]
    #[schemars(skip)]
    pub(crate) present: u32,
}

impl StyleRefinement {
    #[inline(always)]
    fn untracked_mask() -> u32 {
        STYLE_MASK_ALL
    }

    #[inline(always)]
    pub(crate) fn empty_tracked() -> Self {
        Self {
            display: None,
            visibility: None,
            overflow: Default::default(),
            scrollbar_width: None,
            allow_concurrent_scroll: None,
            restrict_scroll_to_axis: None,
            position: None,
            inset: Default::default(),
            size: Default::default(),
            min_size: Default::default(),
            max_size: Default::default(),
            aspect_ratio: None,
            margin: Default::default(),
            padding: Default::default(),
            border_widths: Default::default(),
            align_items: None,
            align_self: None,
            align_content: None,
            justify_content: None,
            gap: Default::default(),
            flex_direction: None,
            flex_wrap: None,
            flex_basis: None,
            flex_grow: None,
            flex_shrink: None,
            background: None,
            border_color: None,
            border_style: None,
            corner_radii: Default::default(),
            box_shadow: None,
            text: Default::default(),
            mouse_cursor: None,
            opacity: None,
            glass_surface: None,
            opacity_group: None,
            shadow_outside_only: None,
            scale: None,
            scale_xy: None,
            rotation: None,
            grid_cols: None,
            grid_rows: None,
            grid_location: None,
            #[cfg(debug_assertions)]
            debug: None,
            #[cfg(debug_assertions)]
            debug_below: None,
            present: 0,
        }
    }

    #[inline]
    pub(crate) fn clear_fast(&mut self) {
        let mask = self.present;
        if mask == 0 {
            return;
        }
        if mask & STYLE_BIT_DISPLAY != 0 {
            self.display = None;
        }
        if mask & STYLE_BIT_VISIBILITY != 0 {
            self.visibility = None;
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            self.overflow = Default::default();
            self.scrollbar_width = None;
            self.allow_concurrent_scroll = None;
            self.restrict_scroll_to_axis = None;
        }
        if mask & STYLE_BIT_POSITION != 0 {
            self.position = None;
            self.inset = Default::default();
        }
        if mask & STYLE_BIT_SIZE != 0 {
            self.size = Default::default();
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            self.min_size = Default::default();
            self.max_size = Default::default();
            self.aspect_ratio = None;
        }
        if mask & STYLE_BIT_MARGIN != 0 {
            self.margin = Default::default();
        }
        if mask & STYLE_BIT_PADDING != 0 {
            self.padding = Default::default();
        }
        if mask & STYLE_BIT_BORDER != 0 {
            self.border_widths = Default::default();
            self.border_color = None;
            self.border_style = None;
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            self.align_items = None;
            self.align_self = None;
            self.align_content = None;
            self.justify_content = None;
        }
        if mask & STYLE_BIT_GAP != 0 {
            self.gap = Default::default();
        }
        if mask & STYLE_BIT_FLEX != 0 {
            self.flex_direction = None;
            self.flex_wrap = None;
            self.flex_basis = None;
            self.flex_grow = None;
            self.flex_shrink = None;
        }
        if mask & STYLE_BIT_BACKGROUND != 0 {
            self.background = None;
        }
        if mask & STYLE_BIT_CORNERS != 0 {
            self.corner_radii = Default::default();
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            self.box_shadow = None;
            self.shadow_outside_only = None;
        }
        if mask & STYLE_BIT_TEXT != 0 && !refineable::IsEmpty::is_empty(&self.text) {
            self.text = Default::default();
        }
        if mask & STYLE_BIT_CURSOR != 0 {
            self.mouse_cursor = None;
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            self.opacity = None;
            self.glass_surface = None;
            self.opacity_group = None;
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            self.scale = None;
            self.scale_xy = None;
            self.rotation = None;
        }
        if mask & STYLE_BIT_GRID != 0 {
            self.grid_cols = None;
            self.grid_rows = None;
            self.grid_location = None;
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            self.debug = None;
            self.debug_below = None;
        }
        self.present = 0;
    }

    #[allow(missing_docs)]
    pub fn is_some(&self) -> bool {
        !refineable::IsEmpty::is_empty(self)
    }

    #[inline]
    pub(crate) fn only_solid_bg(&mut self) -> Option<Hsla> {
        let Fill::Color(bg) = self.background.take()?;
        if bg.tag == BackgroundTag::Solid && refineable::IsEmpty::is_empty(self) {
            return Some(bg.solid);
        }
        self.background = Some(Fill::Color(bg));
        None
    }

    /// The grid location of this element
    pub fn grid_location_mut(&mut self) -> &mut GridLocation {
        self.present |= STYLE_BIT_GRID;
        self.grid_location.get_or_insert_default()
    }
}

impl Default for StyleRefinement {
    #[inline]
    fn default() -> Self {
        let mut style = Self::empty_tracked();
        style.present = STYLE_MASK_ALL;
        style
    }
}

impl Clone for StyleRefinement {
    #[inline]
    fn clone(&self) -> Self {
        if self.present == 0 {
            return Self::empty_tracked();
        }
        let mut out = Self::empty_tracked();
        out.present = self.present;
        let mask = self.present;
        if mask & STYLE_BIT_DISPLAY != 0 {
            out.display = self.display;
        }
        if mask & STYLE_BIT_VISIBILITY != 0 {
            out.visibility = self.visibility;
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            out.overflow = self.overflow.clone();
            out.scrollbar_width = self.scrollbar_width;
            out.allow_concurrent_scroll = self.allow_concurrent_scroll;
            out.restrict_scroll_to_axis = self.restrict_scroll_to_axis;
        }
        if mask & STYLE_BIT_POSITION != 0 {
            out.position = self.position;
            out.inset = self.inset.clone();
        }
        if mask & STYLE_BIT_SIZE != 0 {
            out.size = self.size.clone();
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            out.min_size = self.min_size.clone();
            out.max_size = self.max_size.clone();
            out.aspect_ratio = self.aspect_ratio;
        }
        if mask & STYLE_BIT_MARGIN != 0 {
            out.margin = self.margin.clone();
        }
        if mask & STYLE_BIT_PADDING != 0 {
            out.padding = self.padding.clone();
        }
        if mask & STYLE_BIT_BORDER != 0 {
            out.border_widths = self.border_widths.clone();
            out.border_color = self.border_color;
            out.border_style = self.border_style;
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            out.align_items = self.align_items;
            out.align_self = self.align_self;
            out.align_content = self.align_content;
            out.justify_content = self.justify_content;
        }
        if mask & STYLE_BIT_GAP != 0 {
            out.gap = self.gap.clone();
        }
        if mask & STYLE_BIT_FLEX != 0 {
            out.flex_direction = self.flex_direction;
            out.flex_wrap = self.flex_wrap;
            out.flex_basis = self.flex_basis;
            out.flex_grow = self.flex_grow;
            out.flex_shrink = self.flex_shrink;
        }
        if mask & STYLE_BIT_BACKGROUND != 0 {
            out.background = self.background.clone();
        }
        if mask & STYLE_BIT_CORNERS != 0 {
            out.corner_radii = self.corner_radii.clone();
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            out.box_shadow = self.box_shadow.clone();
            out.shadow_outside_only = self.shadow_outside_only;
        }
        if mask & STYLE_BIT_TEXT != 0 {
            out.text = self.text.clone();
        }
        if mask & STYLE_BIT_CURSOR != 0 {
            out.mouse_cursor = self.mouse_cursor;
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            out.opacity = self.opacity;
            out.glass_surface = self.glass_surface;
            out.opacity_group = self.opacity_group;
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            out.scale = self.scale;
            out.scale_xy = self.scale_xy;
            out.rotation = self.rotation;
        }
        if mask & STYLE_BIT_GRID != 0 {
            out.grid_cols = self.grid_cols;
            out.grid_rows = self.grid_rows;
            out.grid_location = self.grid_location.clone();
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            out.debug = self.debug;
            out.debug_below = self.debug_below;
        }
        out
    }
}

impl PartialEq for StyleRefinement {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        let mask = self.present | other.present;
        if mask == 0 {
            return true;
        }
        if mask & STYLE_BIT_DISPLAY != 0 && self.display != other.display {
            return false;
        }
        if mask & STYLE_BIT_VISIBILITY != 0 && self.visibility != other.visibility {
            return false;
        }
        if mask & STYLE_BIT_OVERFLOW != 0
            && (self.overflow != other.overflow
                || self.scrollbar_width != other.scrollbar_width
                || self.allow_concurrent_scroll != other.allow_concurrent_scroll
                || self.restrict_scroll_to_axis != other.restrict_scroll_to_axis)
        {
            return false;
        }
        if mask & STYLE_BIT_POSITION != 0
            && (self.position != other.position || self.inset != other.inset)
        {
            return false;
        }
        if mask & STYLE_BIT_SIZE != 0 && self.size != other.size {
            return false;
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0
            && (self.min_size != other.min_size
                || self.max_size != other.max_size
                || self.aspect_ratio != other.aspect_ratio)
        {
            return false;
        }
        if mask & STYLE_BIT_MARGIN != 0 && self.margin != other.margin {
            return false;
        }
        if mask & STYLE_BIT_PADDING != 0 && self.padding != other.padding {
            return false;
        }
        if mask & STYLE_BIT_BORDER != 0
            && (self.border_widths != other.border_widths
                || self.border_color != other.border_color
                || self.border_style != other.border_style)
        {
            return false;
        }
        if mask & STYLE_BIT_ALIGN != 0
            && (self.align_items != other.align_items
                || self.align_self != other.align_self
                || self.align_content != other.align_content
                || self.justify_content != other.justify_content)
        {
            return false;
        }
        if mask & STYLE_BIT_GAP != 0 && self.gap != other.gap {
            return false;
        }
        if mask & STYLE_BIT_FLEX != 0
            && (self.flex_direction != other.flex_direction
                || self.flex_wrap != other.flex_wrap
                || self.flex_basis != other.flex_basis
                || self.flex_grow != other.flex_grow
                || self.flex_shrink != other.flex_shrink)
        {
            return false;
        }
        if mask & STYLE_BIT_BACKGROUND != 0 && self.background != other.background {
            return false;
        }
        if mask & STYLE_BIT_CORNERS != 0 && self.corner_radii != other.corner_radii {
            return false;
        }
        if mask & STYLE_BIT_SHADOW != 0
            && (self.box_shadow != other.box_shadow
                || self.shadow_outside_only != other.shadow_outside_only)
        {
            return false;
        }
        if mask & STYLE_BIT_TEXT != 0 && self.text != other.text {
            return false;
        }
        if mask & STYLE_BIT_CURSOR != 0 && self.mouse_cursor != other.mouse_cursor {
            return false;
        }
        if mask & STYLE_BIT_OPACITY != 0
            && (self.glass_surface != other.glass_surface
                || self.opacity != other.opacity
                || self.opacity_group != other.opacity_group)
        {
            return false;
        }
        if mask & STYLE_BIT_TRANSFORM != 0
            && (self.scale != other.scale
                || self.scale_xy != other.scale_xy
                || self.rotation != other.rotation)
        {
            return false;
        }
        if mask & STYLE_BIT_GRID != 0
            && (self.grid_cols != other.grid_cols
                || self.grid_rows != other.grid_rows
                || self.grid_location != other.grid_location)
        {
            return false;
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0
            && (self.debug != other.debug || self.debug_below != other.debug_below)
        {
            return false;
        }
        true
    }
}

impl std::fmt::Debug for StyleRefinement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("StyleRefinement");
        let mut all_some = true;
        macro_rules! dbg_field {
            ($name:ident) => {
                if self.$name.is_some() {
                    s.field(stringify!($name), &self.$name);
                } else {
                    all_some = false;
                }
            };
        }
        dbg_field!(display);
        dbg_field!(visibility);
        dbg_field!(overflow);
        dbg_field!(scrollbar_width);
        dbg_field!(allow_concurrent_scroll);
        dbg_field!(restrict_scroll_to_axis);
        dbg_field!(position);
        dbg_field!(inset);
        dbg_field!(size);
        dbg_field!(min_size);
        dbg_field!(max_size);
        dbg_field!(aspect_ratio);
        dbg_field!(margin);
        dbg_field!(padding);
        dbg_field!(border_widths);
        dbg_field!(align_items);
        dbg_field!(align_self);
        dbg_field!(align_content);
        dbg_field!(justify_content);
        dbg_field!(gap);
        dbg_field!(flex_direction);
        dbg_field!(flex_wrap);
        dbg_field!(flex_basis);
        dbg_field!(flex_grow);
        dbg_field!(flex_shrink);
        dbg_field!(background);
        dbg_field!(border_color);
        dbg_field!(border_style);
        dbg_field!(corner_radii);
        dbg_field!(box_shadow);
        dbg_field!(text);
        dbg_field!(mouse_cursor);
        dbg_field!(opacity);
        dbg_field!(glass_surface);
        dbg_field!(opacity_group);
        dbg_field!(shadow_outside_only);
        dbg_field!(scale);
        dbg_field!(scale_xy);
        dbg_field!(rotation);
        dbg_field!(grid_cols);
        dbg_field!(grid_rows);
        dbg_field!(grid_location);
        #[cfg(debug_assertions)]
        {
            dbg_field!(debug);
            dbg_field!(debug_below);
        }
        if all_some {
            s.finish()
        } else {
            s.finish_non_exhaustive()
        }
    }
}

impl refineable::IsEmpty for StyleRefinement {
    #[inline]
    fn is_empty(&self) -> bool {
        let mask = self.present;
        if mask == 0 {
            return true;
        }
        if mask & STYLE_BIT_DISPLAY != 0 && self.display.is_some() {
            return false;
        }
        if mask & STYLE_BIT_VISIBILITY != 0 && self.visibility.is_some() {
            return false;
        }
        if mask & STYLE_BIT_OVERFLOW != 0
            && (!self.overflow.is_empty()
                || self.scrollbar_width.is_some()
                || self.allow_concurrent_scroll.is_some()
                || self.restrict_scroll_to_axis.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_POSITION != 0 && (self.position.is_some() || !self.inset.is_empty()) {
            return false;
        }
        if mask & STYLE_BIT_SIZE != 0 && !self.size.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0
            && (!self.min_size.is_empty()
                || !self.max_size.is_empty()
                || self.aspect_ratio.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_MARGIN != 0 && !self.margin.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_PADDING != 0 && !self.padding.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_BORDER != 0
            && (!self.border_widths.is_empty()
                || self.border_color.is_some()
                || self.border_style.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_ALIGN != 0
            && (self.align_items.is_some()
                || self.align_self.is_some()
                || self.align_content.is_some()
                || self.justify_content.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_GAP != 0 && !self.gap.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_FLEX != 0
            && (self.flex_direction.is_some()
                || self.flex_wrap.is_some()
                || self.flex_basis.is_some()
                || self.flex_grow.is_some()
                || self.flex_shrink.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_BACKGROUND != 0 && self.background.is_some() {
            return false;
        }
        if mask & STYLE_BIT_CORNERS != 0 && !self.corner_radii.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_SHADOW != 0
            && (self.box_shadow.is_some() || self.shadow_outside_only.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_TEXT != 0 && !self.text.is_empty() {
            return false;
        }
        if mask & STYLE_BIT_CURSOR != 0 && self.mouse_cursor.is_some() {
            return false;
        }
        if mask & STYLE_BIT_OPACITY != 0
            && (self.glass_surface.is_some()
                || self.opacity.is_some()
                || self.opacity_group.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_TRANSFORM != 0
            && (self.scale.is_some() || self.scale_xy.is_some() || self.rotation.is_some())
        {
            return false;
        }
        if mask & STYLE_BIT_GRID != 0
            && (self.grid_cols.is_some()
                || self.grid_rows.is_some()
                || self.grid_location.is_some())
        {
            return false;
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 && (self.debug.is_some() || self.debug_below.is_some()) {
            return false;
        }
        true
    }
}

impl Refineable for Style {
    type Refinement = StyleRefinement;

    #[inline]
    fn refine(&mut self, refinement: &StyleRefinement) {
        let mask = refinement.present;
        if mask == 0 {
            return;
        }
        if mask & STYLE_BIT_DISPLAY != 0
            && let Some(v) = refinement.display
        {
            self.display = v;
        }
        if mask & STYLE_BIT_VISIBILITY != 0
            && let Some(v) = refinement.visibility
        {
            self.visibility = v;
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            self.overflow.refine(&refinement.overflow);
            if let Some(v) = refinement.scrollbar_width {
                self.scrollbar_width = v;
            }
            if let Some(v) = refinement.allow_concurrent_scroll {
                self.allow_concurrent_scroll = v;
            }
            if let Some(v) = refinement.restrict_scroll_to_axis {
                self.restrict_scroll_to_axis = v;
            }
        }
        if mask & STYLE_BIT_POSITION != 0 {
            if let Some(v) = refinement.position {
                self.position = v;
            }
            self.inset.refine(&refinement.inset);
        }
        if mask & STYLE_BIT_SIZE != 0 {
            self.size.refine(&refinement.size);
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            self.min_size.refine(&refinement.min_size);
            self.max_size.refine(&refinement.max_size);
            if let Some(v) = refinement.aspect_ratio {
                self.aspect_ratio = Some(v);
            }
        }
        if mask & STYLE_BIT_MARGIN != 0 {
            self.margin.refine(&refinement.margin);
        }
        if mask & STYLE_BIT_PADDING != 0 {
            self.padding.refine(&refinement.padding);
        }
        if mask & STYLE_BIT_BORDER != 0 {
            self.border_widths.refine(&refinement.border_widths);
            if let Some(v) = refinement.border_color {
                self.border_color = Some(v);
            }
            if let Some(v) = refinement.border_style {
                self.border_style = v;
            }
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            if let Some(v) = refinement.align_items {
                self.align_items = Some(v);
            }
            if let Some(v) = refinement.align_self {
                self.align_self = Some(v);
            }
            if let Some(v) = refinement.align_content {
                self.align_content = Some(v);
            }
            if let Some(v) = refinement.justify_content {
                self.justify_content = Some(v);
            }
        }
        if mask & STYLE_BIT_GAP != 0 {
            self.gap.refine(&refinement.gap);
        }
        if mask & STYLE_BIT_FLEX != 0 {
            if let Some(v) = refinement.flex_direction {
                self.flex_direction = v;
            }
            if let Some(v) = refinement.flex_wrap {
                self.flex_wrap = v;
            }
            if let Some(v) = refinement.flex_basis {
                self.flex_basis = v;
            }
            if let Some(v) = refinement.flex_grow {
                self.flex_grow = v;
            }
            if let Some(v) = refinement.flex_shrink {
                self.flex_shrink = v;
            }
        }
        if mask & STYLE_BIT_BACKGROUND != 0
            && let Some(v) = &refinement.background
        {
            self.background = Some(v.clone());
        }
        if mask & STYLE_BIT_CORNERS != 0 {
            self.corner_radii.refine(&refinement.corner_radii);
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            if let Some(v) = &refinement.box_shadow {
                self.box_shadow = v.clone();
            }
            if let Some(v) = refinement.shadow_outside_only {
                self.shadow_outside_only = v;
            }
        }
        if mask & STYLE_BIT_TEXT != 0 {
            self.text.refine(&refinement.text);
        }
        if mask & STYLE_BIT_CURSOR != 0
            && let Some(v) = refinement.mouse_cursor
        {
            self.mouse_cursor = Some(v);
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            if let Some(v) = refinement.opacity {
                self.opacity = Some(v);
            }
            if let Some(v) = refinement.glass_surface {
                self.glass_surface = Some(v);
            }
            if let Some(v) = refinement.opacity_group {
                self.opacity_group = v;
            }
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            if let Some(v) = refinement.scale {
                self.scale = Some(v);
            }
            if let Some(v) = refinement.scale_xy {
                self.scale_xy = Some(v);
            }
            if let Some(v) = refinement.rotation {
                self.rotation = Some(v);
            }
        }
        if mask & STYLE_BIT_GRID != 0 {
            if let Some(v) = refinement.grid_cols {
                self.grid_cols = Some(v);
            }
            if let Some(v) = refinement.grid_rows {
                self.grid_rows = Some(v);
            }
            if let Some(v) = &refinement.grid_location {
                self.grid_location = Some(v.clone());
            }
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            if let Some(v) = refinement.debug {
                self.debug = v;
            }
            if let Some(v) = refinement.debug_below {
                self.debug_below = v;
            }
        }
    }

    #[inline]
    fn refined(mut self, refinement: StyleRefinement) -> Self {
        self.refine(&refinement);
        self
    }

    fn is_superset_of(&self, refinement: &StyleRefinement) -> bool {
        let mask = refinement.present;
        if mask == 0 {
            return true;
        }
        if mask & STYLE_BIT_DISPLAY != 0
            && let Some(v) = &refinement.display
            && &self.display != v
        {
            return false;
        }
        if mask & STYLE_BIT_VISIBILITY != 0
            && let Some(v) = &refinement.visibility
            && &self.visibility != v
        {
            return false;
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            if !self.overflow.is_superset_of(&refinement.overflow) {
                return false;
            }
            if let Some(v) = &refinement.scrollbar_width
                && &self.scrollbar_width != v
            {
                return false;
            }
            if let Some(v) = &refinement.allow_concurrent_scroll
                && &self.allow_concurrent_scroll != v
            {
                return false;
            }
            if let Some(v) = &refinement.restrict_scroll_to_axis
                && &self.restrict_scroll_to_axis != v
            {
                return false;
            }
        }
        if mask & STYLE_BIT_POSITION != 0 {
            if let Some(v) = &refinement.position
                && &self.position != v
            {
                return false;
            }
            if !self.inset.is_superset_of(&refinement.inset) {
                return false;
            }
        }
        if mask & STYLE_BIT_SIZE != 0 && !self.size.is_superset_of(&refinement.size) {
            return false;
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            if !self.min_size.is_superset_of(&refinement.min_size)
                || !self.max_size.is_superset_of(&refinement.max_size)
            {
                return false;
            }
            if refinement.aspect_ratio.is_some() && self.aspect_ratio != refinement.aspect_ratio {
                return false;
            }
        }
        if mask & STYLE_BIT_MARGIN != 0 && !self.margin.is_superset_of(&refinement.margin) {
            return false;
        }
        if mask & STYLE_BIT_PADDING != 0 && !self.padding.is_superset_of(&refinement.padding) {
            return false;
        }
        if mask & STYLE_BIT_BORDER != 0 {
            if !self.border_widths.is_superset_of(&refinement.border_widths) {
                return false;
            }
            if refinement.border_color.is_some() && self.border_color != refinement.border_color {
                return false;
            }
            if let Some(v) = &refinement.border_style
                && &self.border_style != v
            {
                return false;
            }
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            if refinement.align_items.is_some() && self.align_items != refinement.align_items {
                return false;
            }
            if refinement.align_self.is_some() && self.align_self != refinement.align_self {
                return false;
            }
            if refinement.align_content.is_some() && self.align_content != refinement.align_content
            {
                return false;
            }
            if refinement.justify_content.is_some()
                && self.justify_content != refinement.justify_content
            {
                return false;
            }
        }
        if mask & STYLE_BIT_GAP != 0 && !self.gap.is_superset_of(&refinement.gap) {
            return false;
        }
        if mask & STYLE_BIT_FLEX != 0 {
            if let Some(v) = &refinement.flex_direction
                && &self.flex_direction != v
            {
                return false;
            }
            if let Some(v) = &refinement.flex_wrap
                && &self.flex_wrap != v
            {
                return false;
            }
            if let Some(v) = &refinement.flex_basis
                && &self.flex_basis != v
            {
                return false;
            }
            if let Some(v) = &refinement.flex_grow
                && &self.flex_grow != v
            {
                return false;
            }
            if let Some(v) = &refinement.flex_shrink
                && &self.flex_shrink != v
            {
                return false;
            }
        }
        if mask & STYLE_BIT_BACKGROUND != 0
            && refinement.background.is_some()
            && self.background != refinement.background
        {
            return false;
        }
        if mask & STYLE_BIT_CORNERS != 0
            && !self.corner_radii.is_superset_of(&refinement.corner_radii)
        {
            return false;
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            if let Some(v) = &refinement.box_shadow
                && &self.box_shadow != v
            {
                return false;
            }
            if let Some(v) = &refinement.shadow_outside_only
                && &self.shadow_outside_only != v
            {
                return false;
            }
        }
        if mask & STYLE_BIT_TEXT != 0 && !self.text.is_superset_of(&refinement.text) {
            return false;
        }
        if mask & STYLE_BIT_CURSOR != 0
            && refinement.mouse_cursor.is_some()
            && self.mouse_cursor != refinement.mouse_cursor
        {
            return false;
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            if refinement.opacity.is_some() && self.opacity != refinement.opacity {
                return false;
            }
            if refinement.glass_surface.is_some() && self.glass_surface != refinement.glass_surface
            {
                return false;
            }
            if let Some(v) = &refinement.opacity_group
                && &self.opacity_group != v
            {
                return false;
            }
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            if refinement.scale.is_some() && self.scale != refinement.scale {
                return false;
            }
            if refinement.scale_xy.is_some() && self.scale_xy != refinement.scale_xy {
                return false;
            }
            if refinement.rotation.is_some() && self.rotation != refinement.rotation {
                return false;
            }
        }
        if mask & STYLE_BIT_GRID != 0 {
            if refinement.grid_cols.is_some() && self.grid_cols != refinement.grid_cols {
                return false;
            }
            if refinement.grid_rows.is_some() && self.grid_rows != refinement.grid_rows {
                return false;
            }
            if refinement.grid_location.is_some() && self.grid_location != refinement.grid_location
            {
                return false;
            }
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            if let Some(v) = &refinement.debug
                && &self.debug != v
            {
                return false;
            }
            if let Some(v) = &refinement.debug_below
                && &self.debug_below != v
            {
                return false;
            }
        }
        true
    }

    fn subtract(&self, refinement: &StyleRefinement) -> StyleRefinement {
        macro_rules! sub_val {
            ($field:ident) => {
                if let Some(v) = &refinement.$field {
                    if &self.$field == v {
                        None
                    } else {
                        Some(self.$field.clone())
                    }
                } else {
                    Some(self.$field.clone())
                }
            };
        }
        macro_rules! sub_opt {
            ($field:ident) => {
                if self.$field == refinement.$field {
                    None
                } else {
                    self.$field.clone()
                }
            };
        }
        StyleRefinement {
            display: sub_val!(display),
            visibility: sub_val!(visibility),
            overflow: self.overflow.subtract(&refinement.overflow),
            scrollbar_width: sub_val!(scrollbar_width),
            allow_concurrent_scroll: sub_val!(allow_concurrent_scroll),
            restrict_scroll_to_axis: sub_val!(restrict_scroll_to_axis),
            position: sub_val!(position),
            inset: self.inset.subtract(&refinement.inset),
            size: self.size.subtract(&refinement.size),
            min_size: self.min_size.subtract(&refinement.min_size),
            max_size: self.max_size.subtract(&refinement.max_size),
            aspect_ratio: sub_opt!(aspect_ratio),
            margin: self.margin.subtract(&refinement.margin),
            padding: self.padding.subtract(&refinement.padding),
            border_widths: self.border_widths.subtract(&refinement.border_widths),
            align_items: sub_opt!(align_items),
            align_self: sub_opt!(align_self),
            align_content: sub_opt!(align_content),
            justify_content: sub_opt!(justify_content),
            gap: self.gap.subtract(&refinement.gap),
            flex_direction: sub_val!(flex_direction),
            flex_wrap: sub_val!(flex_wrap),
            flex_basis: sub_val!(flex_basis),
            flex_grow: sub_val!(flex_grow),
            flex_shrink: sub_val!(flex_shrink),
            background: sub_opt!(background),
            border_color: sub_opt!(border_color),
            border_style: sub_val!(border_style),
            corner_radii: self.corner_radii.subtract(&refinement.corner_radii),
            box_shadow: sub_val!(box_shadow),
            text: self.text.subtract(&refinement.text),
            mouse_cursor: sub_opt!(mouse_cursor),
            opacity: sub_opt!(opacity),
            glass_surface: sub_opt!(glass_surface),
            opacity_group: sub_val!(opacity_group),
            shadow_outside_only: sub_val!(shadow_outside_only),
            scale: sub_opt!(scale),
            scale_xy: sub_opt!(scale_xy),
            rotation: sub_opt!(rotation),
            grid_cols: sub_opt!(grid_cols),
            grid_rows: sub_opt!(grid_rows),
            grid_location: sub_opt!(grid_location),
            #[cfg(debug_assertions)]
            debug: sub_val!(debug),
            #[cfg(debug_assertions)]
            debug_below: sub_val!(debug_below),
            present: STYLE_MASK_ALL,
        }
    }
}

impl Refineable for StyleRefinement {
    type Refinement = StyleRefinement;

    #[inline]
    fn refine(&mut self, refinement: &StyleRefinement) {
        let mask = refinement.present;
        if mask == 0 {
            return;
        }
        self.present |= mask;
        if mask & STYLE_BIT_DISPLAY != 0
            && let Some(v) = refinement.display
        {
            self.display = Some(v);
        }
        if mask & STYLE_BIT_VISIBILITY != 0
            && let Some(v) = refinement.visibility
        {
            self.visibility = Some(v);
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            self.overflow.refine(&refinement.overflow);
            if let Some(v) = refinement.scrollbar_width {
                self.scrollbar_width = Some(v);
            }
            if let Some(v) = refinement.allow_concurrent_scroll {
                self.allow_concurrent_scroll = Some(v);
            }
            if let Some(v) = refinement.restrict_scroll_to_axis {
                self.restrict_scroll_to_axis = Some(v);
            }
        }
        if mask & STYLE_BIT_POSITION != 0 {
            if let Some(v) = refinement.position {
                self.position = Some(v);
            }
            self.inset.refine(&refinement.inset);
        }
        if mask & STYLE_BIT_SIZE != 0 {
            self.size.refine(&refinement.size);
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            self.min_size.refine(&refinement.min_size);
            self.max_size.refine(&refinement.max_size);
            if let Some(v) = refinement.aspect_ratio {
                self.aspect_ratio = Some(v);
            }
        }
        if mask & STYLE_BIT_MARGIN != 0 {
            self.margin.refine(&refinement.margin);
        }
        if mask & STYLE_BIT_PADDING != 0 {
            self.padding.refine(&refinement.padding);
        }
        if mask & STYLE_BIT_BORDER != 0 {
            self.border_widths.refine(&refinement.border_widths);
            if let Some(v) = refinement.border_color {
                self.border_color = Some(v);
            }
            if let Some(v) = refinement.border_style {
                self.border_style = Some(v);
            }
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            if let Some(v) = refinement.align_items {
                self.align_items = Some(v);
            }
            if let Some(v) = refinement.align_self {
                self.align_self = Some(v);
            }
            if let Some(v) = refinement.align_content {
                self.align_content = Some(v);
            }
            if let Some(v) = refinement.justify_content {
                self.justify_content = Some(v);
            }
        }
        if mask & STYLE_BIT_GAP != 0 {
            self.gap.refine(&refinement.gap);
        }
        if mask & STYLE_BIT_FLEX != 0 {
            if let Some(v) = refinement.flex_direction {
                self.flex_direction = Some(v);
            }
            if let Some(v) = refinement.flex_wrap {
                self.flex_wrap = Some(v);
            }
            if let Some(v) = refinement.flex_basis {
                self.flex_basis = Some(v);
            }
            if let Some(v) = refinement.flex_grow {
                self.flex_grow = Some(v);
            }
            if let Some(v) = refinement.flex_shrink {
                self.flex_shrink = Some(v);
            }
        }
        if mask & STYLE_BIT_BACKGROUND != 0
            && let Some(v) = &refinement.background
        {
            self.background = Some(v.clone());
        }
        if mask & STYLE_BIT_CORNERS != 0 {
            self.corner_radii.refine(&refinement.corner_radii);
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            if let Some(v) = &refinement.box_shadow {
                self.box_shadow = Some(v.clone());
            }
            if let Some(v) = refinement.shadow_outside_only {
                self.shadow_outside_only = Some(v);
            }
        }
        if mask & STYLE_BIT_TEXT != 0 {
            self.text.refine(&refinement.text);
        }
        if mask & STYLE_BIT_CURSOR != 0
            && let Some(v) = refinement.mouse_cursor
        {
            self.mouse_cursor = Some(v);
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            if let Some(v) = refinement.opacity {
                self.opacity = Some(v);
            }
            if let Some(v) = refinement.glass_surface {
                self.glass_surface = Some(v);
            }
            if let Some(v) = refinement.opacity_group {
                self.opacity_group = Some(v);
            }
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            if let Some(v) = refinement.scale {
                self.scale = Some(v);
            }
            if let Some(v) = refinement.scale_xy {
                self.scale_xy = Some(v);
            }
            if let Some(v) = refinement.rotation {
                self.rotation = Some(v);
            }
        }
        if mask & STYLE_BIT_GRID != 0 {
            if let Some(v) = refinement.grid_cols {
                self.grid_cols = Some(v);
            }
            if let Some(v) = refinement.grid_rows {
                self.grid_rows = Some(v);
            }
            if let Some(v) = &refinement.grid_location {
                self.grid_location = Some(v.clone());
            }
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            if let Some(v) = refinement.debug {
                self.debug = Some(v);
            }
            if let Some(v) = refinement.debug_below {
                self.debug_below = Some(v);
            }
        }
    }

    #[inline]
    fn refined(mut self, refinement: StyleRefinement) -> Self {
        self.refine(&refinement);
        self
    }

    fn is_superset_of(&self, refinement: &StyleRefinement) -> bool {
        let mask = refinement.present;
        if mask == 0 {
            return true;
        }
        macro_rules! sup_opt {
            ($field:ident) => {
                if refinement.$field.is_some() && self.$field != refinement.$field {
                    return false;
                }
            };
        }
        if mask & STYLE_BIT_DISPLAY != 0 {
            sup_opt!(display);
        }
        if mask & STYLE_BIT_VISIBILITY != 0 {
            sup_opt!(visibility);
        }
        if mask & STYLE_BIT_OVERFLOW != 0 {
            if !self.overflow.is_superset_of(&refinement.overflow) {
                return false;
            }
            sup_opt!(scrollbar_width);
            sup_opt!(allow_concurrent_scroll);
            sup_opt!(restrict_scroll_to_axis);
        }
        if mask & STYLE_BIT_POSITION != 0 {
            sup_opt!(position);
            if !self.inset.is_superset_of(&refinement.inset) {
                return false;
            }
        }
        if mask & STYLE_BIT_SIZE != 0 && !self.size.is_superset_of(&refinement.size) {
            return false;
        }
        if mask & STYLE_BIT_MIN_MAX_SIZE != 0 {
            if !self.min_size.is_superset_of(&refinement.min_size)
                || !self.max_size.is_superset_of(&refinement.max_size)
            {
                return false;
            }
            sup_opt!(aspect_ratio);
        }
        if mask & STYLE_BIT_MARGIN != 0 && !self.margin.is_superset_of(&refinement.margin) {
            return false;
        }
        if mask & STYLE_BIT_PADDING != 0 && !self.padding.is_superset_of(&refinement.padding) {
            return false;
        }
        if mask & STYLE_BIT_BORDER != 0 {
            if !self.border_widths.is_superset_of(&refinement.border_widths) {
                return false;
            }
            sup_opt!(border_color);
            sup_opt!(border_style);
        }
        if mask & STYLE_BIT_ALIGN != 0 {
            sup_opt!(align_items);
            sup_opt!(align_self);
            sup_opt!(align_content);
            sup_opt!(justify_content);
        }
        if mask & STYLE_BIT_GAP != 0 && !self.gap.is_superset_of(&refinement.gap) {
            return false;
        }
        if mask & STYLE_BIT_FLEX != 0 {
            sup_opt!(flex_direction);
            sup_opt!(flex_wrap);
            sup_opt!(flex_basis);
            sup_opt!(flex_grow);
            sup_opt!(flex_shrink);
        }
        if mask & STYLE_BIT_BACKGROUND != 0 {
            sup_opt!(background);
        }
        if mask & STYLE_BIT_CORNERS != 0
            && !self.corner_radii.is_superset_of(&refinement.corner_radii)
        {
            return false;
        }
        if mask & STYLE_BIT_SHADOW != 0 {
            sup_opt!(box_shadow);
            sup_opt!(shadow_outside_only);
        }
        if mask & STYLE_BIT_TEXT != 0 && !self.text.is_superset_of(&refinement.text) {
            return false;
        }
        if mask & STYLE_BIT_CURSOR != 0 {
            sup_opt!(mouse_cursor);
        }
        if mask & STYLE_BIT_OPACITY != 0 {
            sup_opt!(opacity);
            sup_opt!(glass_surface);
            sup_opt!(opacity_group);
        }
        if mask & STYLE_BIT_TRANSFORM != 0 {
            sup_opt!(scale);
            sup_opt!(scale_xy);
            sup_opt!(rotation);
        }
        if mask & STYLE_BIT_GRID != 0 {
            sup_opt!(grid_cols);
            sup_opt!(grid_rows);
            sup_opt!(grid_location);
        }
        #[cfg(debug_assertions)]
        if mask & STYLE_BIT_DEBUG != 0 {
            sup_opt!(debug);
            sup_opt!(debug_below);
        }
        true
    }

    fn subtract(&self, refinement: &StyleRefinement) -> StyleRefinement {
        macro_rules! sub_opt {
            ($field:ident) => {
                if self.$field == refinement.$field {
                    None
                } else {
                    self.$field.clone()
                }
            };
        }
        StyleRefinement {
            display: sub_opt!(display),
            visibility: sub_opt!(visibility),
            overflow: self.overflow.subtract(&refinement.overflow),
            scrollbar_width: sub_opt!(scrollbar_width),
            allow_concurrent_scroll: sub_opt!(allow_concurrent_scroll),
            restrict_scroll_to_axis: sub_opt!(restrict_scroll_to_axis),
            position: sub_opt!(position),
            inset: self.inset.subtract(&refinement.inset),
            size: self.size.subtract(&refinement.size),
            min_size: self.min_size.subtract(&refinement.min_size),
            max_size: self.max_size.subtract(&refinement.max_size),
            aspect_ratio: sub_opt!(aspect_ratio),
            margin: self.margin.subtract(&refinement.margin),
            padding: self.padding.subtract(&refinement.padding),
            border_widths: self.border_widths.subtract(&refinement.border_widths),
            align_items: sub_opt!(align_items),
            align_self: sub_opt!(align_self),
            align_content: sub_opt!(align_content),
            justify_content: sub_opt!(justify_content),
            gap: self.gap.subtract(&refinement.gap),
            flex_direction: sub_opt!(flex_direction),
            flex_wrap: sub_opt!(flex_wrap),
            flex_basis: sub_opt!(flex_basis),
            flex_grow: sub_opt!(flex_grow),
            flex_shrink: sub_opt!(flex_shrink),
            background: sub_opt!(background),
            border_color: sub_opt!(border_color),
            border_style: sub_opt!(border_style),
            corner_radii: self.corner_radii.subtract(&refinement.corner_radii),
            box_shadow: sub_opt!(box_shadow),
            text: self.text.subtract(&refinement.text),
            mouse_cursor: sub_opt!(mouse_cursor),
            opacity: sub_opt!(opacity),
            glass_surface: sub_opt!(glass_surface),
            opacity_group: sub_opt!(opacity_group),
            shadow_outside_only: sub_opt!(shadow_outside_only),
            scale: sub_opt!(scale),
            scale_xy: sub_opt!(scale_xy),
            rotation: sub_opt!(rotation),
            grid_cols: sub_opt!(grid_cols),
            grid_rows: sub_opt!(grid_rows),
            grid_location: sub_opt!(grid_location),
            #[cfg(debug_assertions)]
            debug: sub_opt!(debug),
            #[cfg(debug_assertions)]
            debug_below: sub_opt!(debug_below),
            present: self.present,
        }
    }
}

impl From<StyleRefinement> for Style {
    fn from(value: StyleRefinement) -> Self {
        Self {
            display: value.display.unwrap_or_default(),
            visibility: value.visibility.unwrap_or_default(),
            overflow: value.overflow.into(),
            scrollbar_width: value.scrollbar_width.unwrap_or_default(),
            allow_concurrent_scroll: value.allow_concurrent_scroll.unwrap_or_default(),
            restrict_scroll_to_axis: value.restrict_scroll_to_axis.unwrap_or_default(),
            position: value.position.unwrap_or_default(),
            inset: value.inset.into(),
            size: value.size.into(),
            min_size: value.min_size.into(),
            max_size: value.max_size.into(),
            aspect_ratio: value.aspect_ratio,
            margin: value.margin.into(),
            padding: value.padding.into(),
            border_widths: value.border_widths.into(),
            align_items: value.align_items,
            align_self: value.align_self,
            align_content: value.align_content,
            justify_content: value.justify_content,
            gap: value.gap.into(),
            flex_direction: value.flex_direction.unwrap_or_default(),
            flex_wrap: value.flex_wrap.unwrap_or_default(),
            flex_basis: value.flex_basis.unwrap_or_default(),
            flex_grow: value.flex_grow.unwrap_or_default(),
            flex_shrink: value.flex_shrink.unwrap_or_default(),
            background: value.background,
            border_color: value.border_color,
            border_style: value.border_style.unwrap_or_default(),
            corner_radii: value.corner_radii.into(),
            box_shadow: value.box_shadow.unwrap_or_default(),
            text: value.text,
            mouse_cursor: value.mouse_cursor,
            opacity: value.opacity,
            glass_surface: value.glass_surface,
            opacity_group: value.opacity_group.unwrap_or_default(),
            shadow_outside_only: value.shadow_outside_only.unwrap_or_default(),
            scale: value.scale,
            scale_xy: value.scale_xy,
            rotation: value.rotation,
            grid_cols: value.grid_cols,
            grid_rows: value.grid_rows,
            grid_location: value.grid_location,
            #[cfg(debug_assertions)]
            debug: value.debug.unwrap_or_default(),
            #[cfg(debug_assertions)]
            debug_below: value.debug_below.unwrap_or_default(),
        }
    }
}

impl Styled for StyleRefinement {
    #[inline(always)]
    fn style(&mut self) -> &mut StyleRefinement {
        self.present = STYLE_MASK_ALL;
        self
    }

    #[inline(always)]
    fn style_with_mask(&mut self, mask: u32) -> &mut StyleRefinement {
        self.present |= mask;
        self
    }

    #[inline(always)]
    fn w(mut self, length: impl Clone + Into<Length>) -> Self {
        self.present |= STYLE_BIT_SIZE;
        self.size.width = Some(length.into());
        self
    }

    #[inline(always)]
    fn h(mut self, length: impl Clone + Into<Length>) -> Self {
        self.present |= STYLE_BIT_SIZE;
        self.size.height = Some(length.into());
        self
    }

    #[inline(always)]
    fn size(mut self, length: impl Clone + Into<Length>) -> Self {
        self.present |= STYLE_BIT_SIZE;
        let v = length.into();
        self.size.width = Some(v);
        self.size.height = Some(v);
        self
    }

    #[inline(always)]
    fn w_full(mut self) -> Self {
        self.present |= STYLE_BIT_SIZE;
        self.size.width = Some(crate::relative(1.).into());
        self
    }

    #[inline(always)]
    fn h_full(mut self) -> Self {
        self.present |= STYLE_BIT_SIZE;
        self.size.height = Some(crate::relative(1.).into());
        self
    }

    #[inline(always)]
    fn size_full(mut self) -> Self {
        self.present |= STYLE_BIT_SIZE;
        let v: Length = crate::relative(1.).into();
        self.size.width = Some(v);
        self.size.height = Some(v);
        self
    }

    #[inline(always)]
    fn p(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v = length.into();
        self.padding.top = Some(v);
        self.padding.bottom = Some(v);
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn px(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v = length.into();
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn py(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v = length.into();
        self.padding.top = Some(v);
        self.padding.bottom = Some(v);
        self
    }

    #[inline(always)]
    fn p_1(mut self) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v: DefiniteLength = rems(0.25).into();
        self.padding.top = Some(v);
        self.padding.bottom = Some(v);
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn p_2(mut self) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v: DefiniteLength = rems(0.5).into();
        self.padding.top = Some(v);
        self.padding.bottom = Some(v);
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn p_3(mut self) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v: DefiniteLength = rems(0.75).into();
        self.padding.top = Some(v);
        self.padding.bottom = Some(v);
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn px_2(mut self) -> Self {
        self.present |= STYLE_BIT_PADDING;
        let v: DefiniteLength = rems(0.5).into();
        self.padding.left = Some(v);
        self.padding.right = Some(v);
        self
    }

    #[inline(always)]
    fn gap_1(mut self) -> Self {
        self.present |= STYLE_BIT_GAP;
        let v: DefiniteLength = rems(0.25).into();
        self.gap.width = Some(v);
        self.gap.height = Some(v);
        self
    }

    #[inline(always)]
    fn gap_2(mut self) -> Self {
        self.present |= STYLE_BIT_GAP;
        let v: DefiniteLength = rems(0.5).into();
        self.gap.width = Some(v);
        self.gap.height = Some(v);
        self
    }

    #[inline(always)]
    fn rounded_xs(mut self) -> Self {
        self.present |= STYLE_BIT_CORNERS;
        let v: AbsoluteLength = rems(0.125).into();
        self.corner_radii.top_left = Some(v);
        self.corner_radii.top_right = Some(v);
        self.corner_radii.bottom_left = Some(v);
        self.corner_radii.bottom_right = Some(v);
        self
    }

    #[inline(always)]
    fn rounded_sm(mut self) -> Self {
        self.present |= STYLE_BIT_CORNERS;
        let v: AbsoluteLength = rems(0.25).into();
        self.corner_radii.top_left = Some(v);
        self.corner_radii.top_right = Some(v);
        self.corner_radii.bottom_left = Some(v);
        self.corner_radii.bottom_right = Some(v);
        self
    }

    #[inline(always)]
    fn rounded_md(mut self) -> Self {
        self.present |= STYLE_BIT_CORNERS;
        let v: AbsoluteLength = rems(0.375).into();
        self.corner_radii.top_left = Some(v);
        self.corner_radii.top_right = Some(v);
        self.corner_radii.bottom_left = Some(v);
        self.corner_radii.bottom_right = Some(v);
        self
    }

    #[inline(always)]
    fn rounded_lg(mut self) -> Self {
        self.present |= STYLE_BIT_CORNERS;
        let v: AbsoluteLength = rems(0.5).into();
        self.corner_radii.top_left = Some(v);
        self.corner_radii.top_right = Some(v);
        self.corner_radii.bottom_left = Some(v);
        self.corner_radii.bottom_right = Some(v);
        self
    }

    #[inline(always)]
    fn overflow_hidden(mut self) -> Self {
        self.present |= STYLE_BIT_OVERFLOW;
        self.overflow.x = Some(Overflow::Hidden);
        self.overflow.y = Some(Overflow::Hidden);
        self
    }

    #[inline(always)]
    fn border_color<C: Into<Hsla>>(mut self, border_color: C) -> Self {
        self.present |= STYLE_BIT_BORDER;
        self.border_color = Some(border_color.into());
        self
    }

    #[inline(always)]
    fn border_1(mut self) -> Self {
        self.present |= STYLE_BIT_BORDER;
        let v: AbsoluteLength = px(1.).into();
        self.border_widths.top = Some(v);
        self.border_widths.bottom = Some(v);
        self.border_widths.left = Some(v);
        self.border_widths.right = Some(v);
        self
    }

    #[inline(always)]
    fn cursor_pointer(mut self) -> Self {
        self.present |= STYLE_BIT_CURSOR;
        self.mouse_cursor = Some(CursorStyle::PointingHand);
        self
    }
}

/// The value of the visibility property, similar to the CSS property `visibility`
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Visibility {
    /// The element should be drawn as normal.
    #[default]
    Visible,
    /// The element should not be drawn, but should still take up space in the layout.
    Hidden,
}

/// The possible values of the box-shadow property
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoxShadow {
    /// What color should the shadow have?
    pub color: Hsla,
    /// How should it be offset from its element?
    pub offset: Point<Pixels>,
    /// How much should the shadow be blurred?
    pub blur_radius: Pixels,
    /// How much should the shadow spread?
    pub spread_radius: Pixels,
    /// Whether this is an inset shadow (drawn inside the element's bounds).
    pub inset: bool,
}

impl BoxShadow {
    /// Creates a new [`BoxShadow`] with the given offset and color, matching the order
    /// of the CSS `box-shadow` property. Use the builder methods to set blur radius,
    /// spread radius, and inset.
    pub fn new(offset_x: Pixels, offset_y: Pixels, color: Hsla) -> Self {
        Self {
            color,
            offset: point(offset_x, offset_y),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }
    }

    /// Sets the shadow blur radius.
    pub fn blur_radius(mut self, blur_radius: Pixels) -> Self {
        self.blur_radius = blur_radius;
        self
    }

    /// Sets the shadow spread radius.
    pub fn spread_radius(mut self, spread_radius: Pixels) -> Self {
        self.spread_radius = spread_radius;
        self
    }

    /// Marks the shadow as inset (drawn inside the element's bounds).
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }
}

/// How to handle whitespace in text
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum WhiteSpace {
    /// Normal line wrapping when text overflows the width of the element
    #[default]
    Normal,
    /// No line wrapping, text will overflow the width of the element
    Nowrap,
}

/// How to truncate text that overflows the width of the element
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum TextOverflow {
    /// Truncate the text at the end when it doesn't fit, and represent this truncation by
    /// displaying the provided string (e.g., "very long te…").
    Truncate(SharedString),
    /// Truncate the text at the start when it doesn't fit, and represent this truncation by
    /// displaying the provided string at the beginning (e.g., "…ong text here").
    /// Typically more adequate for file paths where the end is more important than the beginning.
    TruncateStart(SharedString),
    /// Truncate the text in the middle when it doesn't fit, preserving both the start and end
    /// of the string (e.g., "long fi…name.rs"). Useful for filenames where both the prefix
    /// and the extension are important context.
    TruncateMiddle(SharedString),
}

/// How to align text within the element
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum TextAlign {
    /// Align the text to the left of the element
    #[default]
    Left,

    /// Center the text within the element
    Center,

    /// Align the text to the right of the element
    Right,
}

/// The properties that can be used to style text in GPUI
#[derive(Refineable, Clone, Debug, PartialEq)]
#[refineable(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextStyle {
    /// The color of the text
    pub color: Hsla,

    /// The font family to use
    pub font_family: SharedString,

    /// The font features to use
    pub font_features: FontFeatures,

    /// The fallback fonts to use
    pub font_fallbacks: Option<FontFallbacks>,

    /// The font size to use, in pixels or rems.
    pub font_size: AbsoluteLength,

    /// The line height to use, in pixels or fractions
    pub line_height: DefiniteLength,

    /// The font weight, e.g. bold
    pub font_weight: FontWeight,

    /// The font style, e.g. italic
    pub font_style: FontStyle,

    /// The background color of the text
    pub background_color: Option<Hsla>,

    /// The underline style of the text
    pub underline: Option<UnderlineStyle>,

    /// The strikethrough style of the text
    pub strikethrough: Option<StrikethroughStyle>,

    /// How to handle whitespace in the text
    pub white_space: WhiteSpace,

    /// The text should be truncated if it overflows the width of the element
    pub text_overflow: Option<TextOverflow>,

    /// How the text should be aligned within the element
    pub text_align: TextAlign,

    /// The number of lines to display before truncating the text
    pub line_clamp: Option<usize>,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            color: black(),
            // todo(linux) make this configurable or choose better default
            font_family: ".SystemUIFont".into(),
            font_features: FontFeatures::default(),
            font_fallbacks: None,
            font_size: rems(1.).into(),
            line_height: phi(),
            font_weight: FontWeight::default(),
            font_style: FontStyle::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
            white_space: WhiteSpace::Normal,
            text_overflow: None,
            text_align: TextAlign::default(),
            line_clamp: None,
        }
    }
}

impl TextStyle {
    /// Create a new text style with the given highlighting applied.
    pub fn highlight(mut self, style: impl Into<HighlightStyle>) -> Self {
        let style = style.into();
        if let Some(weight) = style.font_weight {
            self.font_weight = weight;
        }
        if let Some(style) = style.font_style {
            self.font_style = style;
        }

        if let Some(color) = style.color {
            self.color = self.color.blend(color);
        }

        if let Some(factor) = style.fade_out {
            self.color.fade_out(factor);
        }

        if let Some(background_color) = style.background_color {
            self.background_color = Some(background_color);
        }

        if let Some(underline) = style.underline {
            self.underline = Some(underline);
        }

        if let Some(strikethrough) = style.strikethrough {
            self.strikethrough = Some(strikethrough);
        }

        self
    }

    /// Get the font configured for this text style.
    pub fn font(&self) -> Font {
        Font {
            family: self.font_family.clone(),
            features: self.font_features.clone(),
            fallbacks: self.font_fallbacks.clone(),
            weight: self.font_weight,
            style: self.font_style,
        }
    }

    /// Returns the rounded line height in pixels.
    pub fn line_height_in_pixels(&self, rem_size: Pixels) -> Pixels {
        self.line_height.to_pixels(self.font_size, rem_size).round()
    }

    /// Convert this text style into a [`TextRun`], for the given length of the text.
    pub fn to_run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: Font {
                family: self.font_family.clone(),
                features: self.font_features.clone(),
                fallbacks: self.font_fallbacks.clone(),
                weight: self.font_weight,
                style: self.font_style,
            },
            color: self.color,
            background_color: self.background_color,
            underline: self.underline,
            strikethrough: self.strikethrough,
        }
    }
}

/// A highlight style to apply, similar to a `TextStyle` except
/// for a single font, uniformly sized and spaced text.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct HighlightStyle {
    /// The color of the text
    pub color: Option<Hsla>,

    /// The font weight, e.g. bold
    pub font_weight: Option<FontWeight>,

    /// The font style, e.g. italic
    pub font_style: Option<FontStyle>,

    /// The background color of the text
    pub background_color: Option<Hsla>,

    /// The underline style of the text
    pub underline: Option<UnderlineStyle>,

    /// The underline style of the text
    pub strikethrough: Option<StrikethroughStyle>,

    /// Similar to the CSS `opacity` property, this will cause the text to be less vibrant.
    pub fade_out: Option<f32>,
}

impl Eq for HighlightStyle {}

impl Hash for HighlightStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.color.hash(state);
        self.font_weight.hash(state);
        self.font_style.hash(state);
        self.background_color.hash(state);
        self.underline.hash(state);
        self.strikethrough.hash(state);
        state.write_u32(u32::from_be_bytes(
            self.fade_out.map(|f| f.to_be_bytes()).unwrap_or_default(),
        ));
    }
}

impl Style {
    /// Returns true if the style is visible and the background is opaque.
    pub fn has_opaque_background(&self) -> bool {
        self.background
            .as_ref()
            .is_some_and(|fill| fill.color().is_some_and(|color| !color.is_transparent()))
    }

    /// Get the text style in this element style.
    pub fn text_style(&self) -> Option<&TextStyleRefinement> {
        if self.text.is_some() {
            Some(&self.text)
        } else {
            None
        }
    }

    /// The horizontal and vertical scales this element is drawn at:
    /// [`Self::scale`] times [`Self::scale_xy`].
    pub(crate) fn scale_per_axis(&self) -> (f32, f32) {
        let scale = self.scale.unwrap_or(1.);
        let (scale_x, scale_y) = self.scale_xy.unwrap_or((1., 1.));
        (scale * scale_x, scale * scale_y)
    }

    /// Get the content mask for this element style, based on the given bounds.
    /// If the element does not hide its overflow, this will return `None`.
    pub fn overflow_mask(
        &self,
        bounds: Bounds<Pixels>,
        rem_size: Pixels,
    ) -> Option<ContentMask<Pixels>> {
        match self.overflow {
            Point {
                x: Overflow::Visible,
                y: Overflow::Visible,
            } => None,
            _ => {
                let mut min = bounds.origin;
                let mut max = bounds.bottom_right();

                if self
                    .border_color
                    .is_some_and(|color| !color.is_transparent())
                {
                    min.x += self.border_widths.left.to_pixels(rem_size);
                    max.x -= self.border_widths.right.to_pixels(rem_size);
                    min.y += self.border_widths.top.to_pixels(rem_size);
                    max.y -= self.border_widths.bottom.to_pixels(rem_size);
                }

                let bounds = match (
                    self.overflow.x == Overflow::Visible,
                    self.overflow.y == Overflow::Visible,
                ) {
                    // x and y both visible
                    (true, true) => return None,
                    // x visible, y hidden
                    (true, false) => Bounds::from_corners(
                        point(min.x, bounds.origin.y),
                        point(max.x, bounds.bottom_right().y),
                    ),
                    // x hidden, y visible
                    (false, true) => Bounds::from_corners(
                        point(bounds.origin.x, min.y),
                        point(bounds.bottom_right().x, max.y),
                    ),
                    // both hidden
                    (false, false) => Bounds::from_corners(min, max),
                };

                Some(ContentMask { bounds })
            }
        }
    }

    /// Paints the background of an element styled with this style.
    pub fn paint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
        continuation: impl FnOnce(&mut Window, &mut App),
    ) {
        #[cfg(debug_assertions)]
        if self.debug_below {
            cx.set_global(DebugBelow)
        }

        #[cfg(debug_assertions)]
        if self.debug || cx.has_global::<DebugBelow>() {
            window.paint_quad(crate::outline(bounds, crate::red(), BorderStyle::default()));
        }

        let rem_size = window.current_rem_size();
        let has_radii = !self.corner_radii.top_left.is_zero()
            || !self.corner_radii.top_right.is_zero()
            || !self.corner_radii.bottom_right.is_zero()
            || !self.corner_radii.bottom_left.is_zero();
        let corner_radii = if has_radii {
            self.corner_radii
                .to_pixels(rem_size)
                .clamp_radii_for_quad_size(bounds.size)
        } else {
            Corners::default()
        };

        let has_shadows = !self.box_shadow.is_empty();
        if has_shadows {
            if self.shadow_outside_only {
                window.paint_drop_shadows_outside(bounds, corner_radii, &self.box_shadow);
            } else {
                window.paint_drop_shadows(bounds, corner_radii, &self.box_shadow);
            }
        }

        let background_color = self.background.as_ref().and_then(Fill::color);
        if background_color.is_some_and(|color| !color.is_transparent()) {
            let mut border_color = match background_color {
                Some(color) => match color.tag {
                    BackgroundTag::Solid
                    | BackgroundTag::PatternSlash
                    | BackgroundTag::Checkerboard => color.solid,

                    BackgroundTag::LinearGradient => color
                        .colors
                        .first()
                        .map(|stop| stop.color)
                        .unwrap_or_default(),
                },
                None => Hsla::default(),
            };
            border_color.a = 0.;
            window.paint_quad(quad(
                bounds,
                corner_radii,
                background_color.unwrap_or_default(),
                Edges::default(),
                border_color,
                self.border_style,
            ));
        }

        if has_shadows {
            window.paint_inset_shadows(bounds, corner_radii, &self.box_shadow);
        }

        crate::fast::rounded_clip::paint_children(self, bounds, window, cx, continuation);

        if self.is_border_visible() {
            let border_widths = self.border_widths.to_pixels(rem_size);
            let mut background = self.border_color.unwrap_or_default();
            background.a = 0.;
            window.paint_quad(quad(
                bounds,
                corner_radii,
                background,
                border_widths,
                self.border_color.unwrap_or_default(),
                self.border_style,
            ));
        }

        #[cfg(debug_assertions)]
        if self.debug_below {
            cx.remove_global::<DebugBelow>();
        }
    }

    fn is_border_visible(&self) -> bool {
        self.border_color
            .is_some_and(|color| !color.is_transparent())
            && self.border_widths.any(|length| !length.is_zero())
    }
}

impl Default for Style {
    fn default() -> Self {
        Style {
            display: Display::Block,
            visibility: Visibility::Visible,
            overflow: Point {
                x: Overflow::Visible,
                y: Overflow::Visible,
            },
            allow_concurrent_scroll: false,
            restrict_scroll_to_axis: false,
            scrollbar_width: AbsoluteLength::default(),
            position: Position::Relative,
            inset: Edges::auto(),
            margin: Edges::<Length>::zero(),
            padding: Edges::<DefiniteLength>::zero(),
            border_widths: Edges::<AbsoluteLength>::zero(),
            size: Size::auto(),
            min_size: Size::auto(),
            max_size: Size::auto(),
            aspect_ratio: None,
            gap: Size::default(),
            // Alignment
            align_items: None,
            align_self: None,
            align_content: None,
            justify_content: None,
            // Flexbox
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            background: None,
            border_color: None,
            border_style: BorderStyle::default(),
            corner_radii: Corners::default(),
            box_shadow: Default::default(),
            text: TextStyleRefinement::default(),
            mouse_cursor: None,
            opacity: None,
            opacity_group: false,
            glass_surface: None,
            shadow_outside_only: false,
            scale: None,
            scale_xy: None,
            rotation: None,
            grid_rows: None,
            grid_cols: None,
            grid_location: None,

            #[cfg(debug_assertions)]
            debug: false,
            #[cfg(debug_assertions)]
            debug_below: false,
        }
    }
}

/// The properties that can be applied to an underline.
#[derive(
    Refineable, Copy, Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct UnderlineStyle {
    /// The thickness of the underline.
    pub thickness: Pixels,

    /// The color of the underline.
    pub color: Option<Hsla>,

    /// Whether the underline should be wavy, like in a spell checker.
    pub wavy: bool,
}

/// The properties that can be applied to a strikethrough.
#[derive(
    Refineable, Copy, Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct StrikethroughStyle {
    /// The thickness of the strikethrough.
    pub thickness: Pixels,

    /// The color of the strikethrough.
    pub color: Option<Hsla>,
}

/// The kinds of fill that can be applied to a shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Fill {
    /// A solid color fill.
    Color(Background),
}

impl Fill {
    /// Unwrap this fill into a solid color, if it is one.
    ///
    /// If the fill is not a solid color, this method returns `None`.
    pub fn color(&self) -> Option<Background> {
        match self {
            Fill::Color(color) => Some(*color),
        }
    }
}

impl Default for Fill {
    fn default() -> Self {
        Self::Color(Background::default())
    }
}

impl From<Hsla> for Fill {
    fn from(color: Hsla) -> Self {
        Self::Color(color.into())
    }
}

impl From<Rgba> for Fill {
    fn from(color: Rgba) -> Self {
        Self::Color(color.into())
    }
}

impl From<Background> for Fill {
    fn from(background: Background) -> Self {
        Self::Color(background)
    }
}

impl From<TextStyle> for HighlightStyle {
    fn from(other: TextStyle) -> Self {
        Self::from(&other)
    }
}

impl From<&TextStyle> for HighlightStyle {
    fn from(other: &TextStyle) -> Self {
        Self {
            color: Some(other.color),
            font_weight: Some(other.font_weight),
            font_style: Some(other.font_style),
            background_color: other.background_color,
            underline: other.underline,
            strikethrough: other.strikethrough,
            fade_out: None,
        }
    }
}

impl HighlightStyle {
    /// Create a highlight style with just a color
    pub fn color(color: Hsla) -> Self {
        Self {
            color: Some(color),
            ..Default::default()
        }
    }
    /// Blend this highlight style with another.
    /// Non-continuous properties, like font_weight and font_style, are overwritten.
    #[must_use]
    pub fn highlight(self, other: HighlightStyle) -> Self {
        Self {
            color: other
                .color
                .map(|other_color| {
                    if let Some(color) = self.color {
                        color.blend(other_color)
                    } else {
                        other_color
                    }
                })
                .or(self.color),
            font_weight: other.font_weight.or(self.font_weight),
            font_style: other.font_style.or(self.font_style),
            background_color: other.background_color.or(self.background_color),
            underline: other.underline.or(self.underline),
            strikethrough: other.strikethrough.or(self.strikethrough),
            fade_out: other
                .fade_out
                .map(|source_fade| {
                    self.fade_out
                        .map(|dest_fade| (dest_fade * (1. + source_fade)).clamp(0., 1.))
                        .unwrap_or(source_fade)
                })
                .or(self.fade_out),
        }
    }
}

impl From<Hsla> for HighlightStyle {
    fn from(color: Hsla) -> Self {
        Self {
            color: Some(color),
            ..Default::default()
        }
    }
}

impl From<FontWeight> for HighlightStyle {
    fn from(font_weight: FontWeight) -> Self {
        Self {
            font_weight: Some(font_weight),
            ..Default::default()
        }
    }
}

impl From<FontStyle> for HighlightStyle {
    fn from(font_style: FontStyle) -> Self {
        Self {
            font_style: Some(font_style),
            ..Default::default()
        }
    }
}

impl From<Rgba> for HighlightStyle {
    fn from(color: Rgba) -> Self {
        Self {
            color: Some(color.into()),
            ..Default::default()
        }
    }
}

/// Combine and merge the highlights and ranges in the two iterators.
pub fn combine_highlights(
    a: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    b: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    let mut endpoints = Vec::new();
    let mut highlights = Vec::new();
    for (range, highlight) in a.into_iter().chain(b) {
        if !range.is_empty() {
            let highlight_id = highlights.len();
            endpoints.push((range.start, highlight_id, true));
            endpoints.push((range.end, highlight_id, false));
            highlights.push(highlight);
        }
    }
    endpoints.sort_unstable_by_key(|(position, _, _)| *position);
    let mut endpoints = endpoints.into_iter().peekable();

    let mut active_styles = HashSet::default();
    let mut ix = 0;
    iter::from_fn(move || {
        while let Some((endpoint_ix, highlight_id, is_start)) = endpoints.peek() {
            let prev_index = mem::replace(&mut ix, *endpoint_ix);
            if ix > prev_index && !active_styles.is_empty() {
                let current_style = active_styles
                    .iter()
                    .fold(HighlightStyle::default(), |acc, highlight_id| {
                        acc.highlight(highlights[*highlight_id])
                    });
                return Some((prev_index..ix, current_style));
            }

            if *is_start {
                active_styles.insert(*highlight_id);
            } else {
                active_styles.remove(highlight_id);
            }
            endpoints.next();
        }
        None
    })
}

/// Used to control how child nodes are aligned.
/// For Flexbox it controls alignment in the cross axis
/// For Grid it controls alignment in the block axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/align-items)
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum AlignItems {
    /// Items are packed toward the start of the axis
    Start,
    /// Items are packed toward the end of the axis
    End,
    /// Items are packed towards the flex-relative start of the axis.
    ///
    /// For flex containers with flex_direction RowReverse or ColumnReverse this is equivalent
    /// to End. In all other cases it is equivalent to Start.
    FlexStart,
    /// Items are packed towards the flex-relative end of the axis.
    ///
    /// For flex containers with flex_direction RowReverse or ColumnReverse this is equivalent
    /// to Start. In all other cases it is equivalent to End.
    FlexEnd,
    /// Items are packed along the center of the cross axis
    Center,
    /// Items are aligned such as their baselines align
    Baseline,
    /// Stretch to fill the container
    Stretch,
}
/// Used to control how child nodes are aligned.
/// Does not apply to Flexbox, and will be ignored if specified on a flex container
/// For Grid it controls alignment in the inline axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/justify-items)
pub type JustifyItems = AlignItems;
/// Used to control how the specified nodes is aligned.
/// Overrides the parent Node's `AlignItems` property.
/// For Flexbox it controls alignment in the cross axis
/// For Grid it controls alignment in the block axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/align-self)
pub type AlignSelf = AlignItems;
/// Used to control how the specified nodes is aligned.
/// Overrides the parent Node's `JustifyItems` property.
/// Does not apply to Flexbox, and will be ignored if specified on a flex child
/// For Grid it controls alignment in the inline axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/justify-self)
pub type JustifySelf = AlignItems;

/// Sets the distribution of space between and around content items
/// For Flexbox it controls alignment in the cross axis
/// For Grid it controls alignment in the block axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/align-content)
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum AlignContent {
    /// Items are packed toward the start of the axis
    Start,
    /// Items are packed toward the end of the axis
    End,
    /// Items are packed towards the flex-relative start of the axis.
    ///
    /// For flex containers with flex_direction RowReverse or ColumnReverse this is equivalent
    /// to End. In all other cases it is equivalent to Start.
    FlexStart,
    /// Items are packed towards the flex-relative end of the axis.
    ///
    /// For flex containers with flex_direction RowReverse or ColumnReverse this is equivalent
    /// to Start. In all other cases it is equivalent to End.
    FlexEnd,
    /// Items are centered around the middle of the axis
    Center,
    /// Items are stretched to fill the container
    Stretch,
    /// The first and last items are aligned flush with the edges of the container (no gap)
    /// The gap between items is distributed evenly.
    SpaceBetween,
    /// The gap between the first and last items is exactly THE SAME as the gap between items.
    /// The gaps are distributed evenly
    SpaceEvenly,
    /// The gap between the first and last items is exactly HALF the gap between items.
    /// The gaps are distributed evenly in proportion to these ratios.
    SpaceAround,
}

/// Sets the distribution of space between and around content items
/// For Flexbox it controls alignment in the main axis
/// For Grid it controls alignment in the inline axis
///
/// [MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/justify-content)
pub type JustifyContent = AlignContent;

/// Sets the layout used for the children of this node
///
/// The default values depends on on which feature flags are enabled. The order of precedence is: Flex, Grid, Block, None.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum Display {
    /// The children will follow the block layout algorithm
    Block,
    /// The children will follow the flexbox layout algorithm
    #[default]
    Flex,
    /// The children will follow the CSS Grid layout algorithm
    Grid,
    /// The children will not be laid out, and will follow absolute positioning
    None,
}

/// Controls whether flex items are forced onto one line or can wrap onto multiple lines.
///
/// Defaults to [`FlexWrap::NoWrap`]
///
/// [Specification](https://www.w3.org/TR/css-flexbox-1/#flex-wrap-property)
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum FlexWrap {
    /// Items will not wrap and stay on a single line
    #[default]
    NoWrap,
    /// Items will wrap according to this item's [`FlexDirection`]
    Wrap,
    /// Items will wrap in the opposite direction to this item's [`FlexDirection`]
    WrapReverse,
}

/// The direction of the flexbox layout main axis.
///
/// There are always two perpendicular layout axes: main (or primary) and cross (or secondary).
/// Adding items will cause them to be positioned adjacent to each other along the main axis.
/// By varying this value throughout your tree, you can create complex axis-aligned layouts.
///
/// Items are always aligned relative to the cross axis, and justified relative to the main axis.
///
/// The default behavior is [`FlexDirection::Row`].
///
/// [Specification](https://www.w3.org/TR/css-flexbox-1/#flex-direction-property)
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum FlexDirection {
    /// Defines +x as the main axis
    ///
    /// Items will be added from left to right in a row.
    #[default]
    Row,
    /// Defines +y as the main axis
    ///
    /// Items will be added from top to bottom in a column.
    Column,
    /// Defines -x as the main axis
    ///
    /// Items will be added from right to left in a row.
    RowReverse,
    /// Defines -y as the main axis
    ///
    /// Items will be added from bottom to top in a column.
    ColumnReverse,
}

/// How children overflowing their container should affect layout
///
/// In CSS the primary effect of this property is to control whether contents of a parent container that overflow that container should
/// be displayed anyway, be clipped, or trigger the container to become a scroll container. However it also has secondary effects on layout,
/// the main ones being:
///
///   - The automatic minimum size Flexbox/CSS Grid items with non-`Visible` overflow is `0` rather than being content based
///   - `Overflow::Scroll` nodes have space in the layout reserved for a scrollbar (width controlled by the `scrollbar_width` property)
///
/// In Taffy, we only implement the layout related secondary effects as we are not concerned with drawing/painting. The amount of space reserved for
/// a scrollbar is controlled by the `scrollbar_width` property. If this is `0` then `Scroll` behaves identically to `Hidden`.
///
/// <https://developer.mozilla.org/en-US/docs/Web/CSS/overflow>
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum Overflow {
    /// The automatic minimum size of this node as a flexbox/grid item should be based on the size of its content.
    /// Content that overflows this node *should* contribute to the scroll region of its parent.
    #[default]
    Visible,
    /// The automatic minimum size of this node as a flexbox/grid item should be based on the size of its content.
    /// Content that overflows this node should *not* contribute to the scroll region of its parent.
    Clip,
    /// The automatic minimum size of this node as a flexbox/grid item should be `0`.
    /// Content that overflows this node should *not* contribute to the scroll region of its parent.
    Hidden,
    /// The automatic minimum size of this node as a flexbox/grid item should be `0`. Additionally, space should be reserved
    /// for a scrollbar. The amount of space reserved is controlled by the `scrollbar_width` property.
    /// Content that overflows this node should *not* contribute to the scroll region of its parent.
    Scroll,
}

/// The positioning strategy for this item.
///
/// This controls both how the origin is determined for the [`Style::position`] field,
/// and whether or not the item will be controlled by flexbox's layout algorithm.
///
/// WARNING: this enum follows the behavior of [CSS's `position` property](https://developer.mozilla.org/en-US/docs/Web/CSS/position),
/// which can be unintuitive.
///
/// [`Position::Relative`] is the default value, in contrast to the default behavior in CSS.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize, JsonSchema)]
// Copy of taffy::style type of the same name, to derive JsonSchema.
pub enum Position {
    /// The offset is computed relative to the final position given by the layout algorithm.
    /// Offsets do not affect the position of any other items; they are effectively a correction factor applied at the end.
    #[default]
    Relative,
    /// The offset is computed relative to this item's closest positioned ancestor, if any.
    /// Otherwise, it is placed relative to the origin.
    /// No space is created for the item in the page layout, and its size will not be altered.
    ///
    /// WARNING: to opt-out of layouting entirely, you must use [`Display::None`] instead on your [`Style`] object.
    Absolute,
}

impl From<AlignItems> for taffy::style::AlignItems {
    fn from(value: AlignItems) -> Self {
        match value {
            AlignItems::Start => Self::START,
            AlignItems::End => Self::END,
            AlignItems::FlexStart => Self::FLEX_START,
            AlignItems::FlexEnd => Self::FLEX_END,
            AlignItems::Center => Self::CENTER,
            AlignItems::Baseline => Self::BASELINE,
            AlignItems::Stretch => Self::STRETCH,
        }
    }
}

impl From<AlignContent> for taffy::style::AlignContent {
    fn from(value: AlignContent) -> Self {
        match value {
            AlignContent::Start => Self::START,
            AlignContent::End => Self::END,
            AlignContent::FlexStart => Self::FLEX_START,
            AlignContent::FlexEnd => Self::FLEX_END,
            AlignContent::Center => Self::CENTER,
            AlignContent::Stretch => Self::STRETCH,
            AlignContent::SpaceBetween => Self::SPACE_BETWEEN,
            AlignContent::SpaceEvenly => Self::SPACE_EVENLY,
            AlignContent::SpaceAround => Self::SPACE_AROUND,
        }
    }
}

impl From<Display> for taffy::style::Display {
    fn from(value: Display) -> Self {
        match value {
            Display::Block => Self::Block,
            Display::Flex => Self::Flex,
            Display::Grid => Self::Grid,
            Display::None => Self::None,
        }
    }
}

impl From<FlexWrap> for taffy::style::FlexWrap {
    fn from(value: FlexWrap) -> Self {
        match value {
            FlexWrap::NoWrap => Self::NoWrap,
            FlexWrap::Wrap => Self::Wrap,
            FlexWrap::WrapReverse => Self::WrapReverse,
        }
    }
}

impl From<FlexDirection> for taffy::style::FlexDirection {
    fn from(value: FlexDirection) -> Self {
        match value {
            FlexDirection::Row => Self::Row,
            FlexDirection::Column => Self::Column,
            FlexDirection::RowReverse => Self::RowReverse,
            FlexDirection::ColumnReverse => Self::ColumnReverse,
        }
    }
}

impl From<Overflow> for taffy::style::Overflow {
    fn from(value: Overflow) -> Self {
        match value {
            Overflow::Visible => Self::Visible,
            Overflow::Clip => Self::Clip,
            Overflow::Hidden => Self::Hidden,
            Overflow::Scroll => Self::Scroll,
        }
    }
}

impl From<Position> for taffy::style::Position {
    fn from(value: Position) -> Self {
        match value {
            Position::Relative => Self::Relative,
            Position::Absolute => Self::Absolute,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{blue, green, px, red, yellow};

    use super::*;

    use util_macros::perf;

    #[perf]
    fn test_basic_highlight_style_combination() {
        let style_a = HighlightStyle::default();
        let style_b = HighlightStyle::default();
        let style_a = style_a.highlight(style_b);
        assert_eq!(
            style_a,
            HighlightStyle::default(),
            "Combining empty styles should not produce a non-empty style."
        );

        let style_b = HighlightStyle {
            color: Some(red()),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(2.),
                color: Some(blue()),
            }),
            fade_out: Some(0.),
            font_style: Some(FontStyle::Italic),
            font_weight: Some(FontWeight(300.)),
            background_color: Some(yellow()),
            underline: Some(UnderlineStyle {
                thickness: px(2.),
                color: Some(red()),
                wavy: true,
            }),
        };
        let expected_style = style_b;

        let style_a = style_a.highlight(style_b);
        assert_eq!(
            style_a, expected_style,
            "Blending an empty style with another style should return the other style"
        );

        let style_b = style_b.highlight(Default::default());
        assert_eq!(
            style_b, expected_style,
            "Blending a style with an empty style should not change the style."
        );

        let style_c = expected_style;

        let style_d = HighlightStyle {
            color: Some(blue().alpha(0.7)),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(4.),
                color: Some(crate::red()),
            }),
            fade_out: Some(0.),
            font_style: Some(FontStyle::Oblique),
            font_weight: Some(FontWeight(800.)),
            background_color: Some(green()),
            underline: Some(UnderlineStyle {
                thickness: px(4.),
                color: None,
                wavy: false,
            }),
        };

        let expected_style = HighlightStyle {
            color: Some(red().blend(blue().alpha(0.7))),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(4.),
                color: Some(red()),
            }),
            // TODO this does not seem right
            fade_out: Some(0.),
            font_style: Some(FontStyle::Oblique),
            font_weight: Some(FontWeight(800.)),
            background_color: Some(green()),
            underline: Some(UnderlineStyle {
                thickness: px(4.),
                color: None,
                wavy: false,
            }),
        };

        let style_c = style_c.highlight(style_d);
        assert_eq!(
            style_c, expected_style,
            "Blending styles should blend properties where possible and override all others"
        );
    }

    #[perf]
    fn test_combine_highlights() {
        assert_eq!(
            combine_highlights(
                [
                    (0..5, green().into()),
                    (4..10, FontWeight::BOLD.into()),
                    (15..20, yellow().into()),
                ],
                [
                    (2..6, FontStyle::Italic.into()),
                    (1..3, blue().into()),
                    (21..23, red().into()),
                ]
            )
            .collect::<Vec<_>>(),
            [
                (
                    0..1,
                    HighlightStyle {
                        color: Some(green()),
                        ..Default::default()
                    }
                ),
                (
                    1..2,
                    HighlightStyle {
                        color: Some(blue()),
                        ..Default::default()
                    }
                ),
                (
                    2..3,
                    HighlightStyle {
                        color: Some(blue()),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    }
                ),
                (
                    3..4,
                    HighlightStyle {
                        color: Some(green()),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    }
                ),
                (
                    4..5,
                    HighlightStyle {
                        color: Some(green()),
                        font_weight: Some(FontWeight::BOLD),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    }
                ),
                (
                    5..6,
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    }
                ),
                (
                    6..10,
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    }
                ),
                (
                    15..20,
                    HighlightStyle {
                        color: Some(yellow()),
                        ..Default::default()
                    }
                ),
                (
                    21..23,
                    HighlightStyle {
                        color: Some(red()),
                        ..Default::default()
                    }
                )
            ]
        );
    }

    #[perf]
    fn test_text_style_refinement() {
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().text_size(px(20.0)));
        style.refine(&StyleRefinement::default().font_weight(FontWeight::SEMIBOLD));

        assert_eq!(
            Some(AbsoluteLength::from(px(20.0))),
            style.text_style().unwrap().font_size
        );

        assert_eq!(
            Some(FontWeight::SEMIBOLD),
            style.text_style().unwrap().font_weight
        );
    }
}
