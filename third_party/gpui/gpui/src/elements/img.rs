use crate::{
    AnyElement, AnyImageCache, App, Asset, AssetLogger, Bounds, Corners, DefiniteLength, Element,
    ElementId, Entity, GlobalElementId, Hitbox, Image, ImageCache, InspectorElementId,
    InteractiveElement, Interactivity, LayoutId, Length, ObjectFit, Pixels, RenderImage, Resource,
    SharedString, SharedUri, Size, Style, StyleRefinement, Styled, Task, Window, decode_gif_image,
    decode_static_image, decode_webp_image, px, relative,
};
use anyhow::{Result, anyhow};

use futures::{AsyncReadExt as _, Future};
use gpui_util::ResultExt;
use http_client::{
    AsyncBody, HttpClient, HttpRequestExt as _, RedirectPolicy, Request,
    http::header::CONTENT_LENGTH,
};
use image::{ImageError, ImageFormat};
use scheduler::Instant;
use std::{
    cell::{Cell, RefCell},
    fs,
    hash::BuildHasher as _,
    io::{self, Read as _},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Weak},
    time::Duration,
};
use thiserror::Error;

use super::{Stateful, StatefulInteractiveElement};

/// The delay before showing the loading state.
pub const LOADING_DELAY: Duration = Duration::from_millis(200);

const MAX_REMOTE_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

const REMOTE_IMAGE_TIMEOUT: Duration = Duration::from_secs(60);

const MAX_LOCAL_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

const MAX_ERROR_BODY_BYTES: u64 = 1024;

/// A type alias to the resource loader that the `img()` element uses.
///
/// Note: that this is only for Resources, like URLs or file paths.
/// Custom loaders, or external images will not use this asset loader
pub type ImgResourceLoader = AssetLogger<ImageAssetLoader>;

/// A source of image content.
#[derive(Clone)]
pub enum ImageSource {
    /// The image content will be loaded from some resource location
    Resource(Resource),
    /// Cached image data
    Render(Arc<RenderImage>),
    /// Cached image data
    Image(Arc<Image>),
    /// A custom loading function to use
    Custom(Arc<dyn Fn(&mut Window, &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>>>),
}

fn is_uri(uri: &str) -> bool {
    url::Url::from_str(uri).is_ok()
}

impl From<SharedUri> for ImageSource {
    fn from(value: SharedUri) -> Self {
        Self::Resource(Resource::Uri(value))
    }
}

impl<'a> From<&'a str> for ImageSource {
    fn from(s: &'a str) -> Self {
        if is_uri(s) {
            Self::Resource(Resource::Uri(s.to_string().into()))
        } else {
            Self::Resource(Resource::Embedded(s.to_string().into()))
        }
    }
}

impl From<String> for ImageSource {
    fn from(s: String) -> Self {
        if is_uri(&s) {
            Self::Resource(Resource::Uri(s.into()))
        } else {
            Self::Resource(Resource::Embedded(s.into()))
        }
    }
}

impl From<SharedString> for ImageSource {
    fn from(s: SharedString) -> Self {
        s.as_ref().into()
    }
}

const PATH_INTERN_SLOTS: usize = 128;
const PATH_INTERN_PROBES: usize = 4;
const RESOURCE_MEMO_SLOTS: usize = 128;
const RESOURCE_MEMO_PROBES: usize = 4;

struct PathInternTable {
    slots: [Option<(u64, Weak<Path>)>; PATH_INTERN_SLOTS],
    evict: usize,
}

impl PathInternTable {
    fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            evict: 0,
        }
    }

    fn intern(&mut self, key: u64, path: &Path, make: impl FnOnce() -> Arc<Path>) -> Arc<Path> {
        let base = (key as usize) & (PATH_INTERN_SLOTS - 1);
        let mut free_slot = None;
        for probe in 0..PATH_INTERN_PROBES {
            let idx = (base + probe) & (PATH_INTERN_SLOTS - 1);
            match &self.slots[idx] {
                Some((slot_key, weak)) if *slot_key == key => {
                    if let Some(existing) = weak.upgrade() {
                        if existing.as_ref() == path {
                            return existing;
                        }
                    } else if free_slot.is_none() {
                        free_slot = Some(idx);
                    }
                }
                Some((_, weak)) if free_slot.is_none() && weak.strong_count() == 0 => {
                    free_slot = Some(idx);
                }
                None if free_slot.is_none() => {
                    free_slot = Some(idx);
                }
                _ => {}
            }
        }
        let arc = make();
        let target = free_slot.unwrap_or_else(|| {
            let probe = self.evict & (PATH_INTERN_PROBES - 1);
            self.evict = self.evict.wrapping_add(1);
            (base + probe) & (PATH_INTERN_SLOTS - 1)
        });
        self.slots[target] = Some((key, Arc::downgrade(&arc)));
        arc
    }
}

thread_local! {
    static PATH_INTERN: RefCell<PathInternTable> = RefCell::new(PathInternTable::new());
    static RESOURCE_MEMO_EPOCH: Cell<u64> = const { Cell::new(0) };
    static FRAME_RESOURCE_MEMO: RefCell<FrameResourceMemo> = RefCell::new(FrameResourceMemo::new());
    static FRAME_PAINT_TRACK_MEMO: RefCell<FramePaintTrackMemo> =
        RefCell::new(FramePaintTrackMemo::new());
    static PLAIN_IMG_STYLE: RefCell<Style> = RefCell::new(Style::default());
}

#[cfg(test)]
static PATH_DECODE_COUNTS: std::sync::LazyLock<
    parking_lot::Mutex<collections::FxHashMap<PathBuf, usize>>,
> = std::sync::LazyLock::new(|| parking_lot::Mutex::new(collections::FxHashMap::default()));

#[inline]
fn bump_resource_memo_epoch() {
    let _ = RESOURCE_MEMO_EPOCH.try_with(|epoch| {
        epoch.set(epoch.get().wrapping_add(1));
    });
}

#[inline]
fn resource_memo_epoch() -> u64 {
    RESOURCE_MEMO_EPOCH.try_with(Cell::get).unwrap_or(0)
}

#[inline]
fn ptr_slot(ptr: usize) -> usize {
    (((ptr as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15u64) >> 57) as usize)
        & (RESOURCE_MEMO_SLOTS - 1)
}

fn intern_path_ref(path: &Path) -> Arc<Path> {
    let key = collections::FxBuildHasher.hash_one(path);
    PATH_INTERN
        .try_with(|table| table.borrow_mut().intern(key, path, || Arc::from(path)))
        .unwrap_or_else(|_| Arc::from(path))
}

fn intern_path_buf(path: PathBuf) -> Arc<Path> {
    let key = collections::FxBuildHasher.hash_one(path.as_path());
    let mut path = Some(path);
    PATH_INTERN
        .try_with(|table| {
            let mut table = table.borrow_mut();
            let path_ref = path.as_deref().unwrap();
            let base = (key as usize) & (PATH_INTERN_SLOTS - 1);
            let mut free_slot = None;
            for probe in 0..PATH_INTERN_PROBES {
                let idx = (base + probe) & (PATH_INTERN_SLOTS - 1);
                match &table.slots[idx] {
                    Some((slot_key, weak)) if *slot_key == key => {
                        if let Some(existing) = weak.upgrade() {
                            if existing.as_ref() == path_ref {
                                return existing;
                            }
                        } else if free_slot.is_none() {
                            free_slot = Some(idx);
                        }
                    }
                    Some((_, weak)) if free_slot.is_none() && weak.strong_count() == 0 => {
                        free_slot = Some(idx);
                    }
                    None if free_slot.is_none() => {
                        free_slot = Some(idx);
                    }
                    _ => {}
                }
            }
            let arc: Arc<Path> = Arc::from(path.take().unwrap());
            let target = free_slot.unwrap_or_else(|| {
                let probe = table.evict & (PATH_INTERN_PROBES - 1);
                table.evict = table.evict.wrapping_add(1);
                (base + probe) & (PATH_INTERN_SLOTS - 1)
            });
            table.slots[target] = Some((key, Arc::downgrade(&arc)));
            arc
        })
        .unwrap_or_else(|_| Arc::from(path.take().unwrap()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ResourceMemoHeader {
    app_ptr: usize,
    window_id: crate::WindowId,
    frame: u64,
    view: Option<crate::EntityId>,
    painted: Option<usize>,
    loading_assets_len: usize,
    epoch: u64,
}

impl ResourceMemoHeader {
    fn empty() -> Self {
        Self {
            app_ptr: 0,
            window_id: crate::WindowId::from(0),
            frame: u64::MAX,
            view: None,
            painted: None,
            loading_assets_len: 0,
            epoch: u64::MAX,
        }
    }

    #[inline]
    fn current(window: &Window, cx: &App) -> Self {
        let frame = window
            .layout_engine
            .as_ref()
            .map_or(0, |engine| engine.retention.stats.frames);
        let view = window.rendered_entity_stack.last().copied();
        let painted = window
            .retained_state
            .subtree_stack
            .last()
            .and_then(|id| window.next_frame.retained.by_id.get(id).copied());
        Self {
            app_ptr: cx as *const App as usize,
            window_id: window.window_handle().window_id(),
            frame,
            view,
            painted,
            loading_assets_len: cx.loading_assets.len(),
            epoch: resource_memo_epoch(),
        }
    }

    #[inline]
    fn same_scope(&self, other: &Self) -> bool {
        self.app_ptr == other.app_ptr
            && self.window_id == other.window_id
            && self.frame == other.frame
            && self.view == other.view
            && self.painted == other.painted
            && self.epoch == other.epoch
    }
}

enum ResourceMemoValue {
    Loaded(Weak<RenderImage>),
    Pending,
}

struct ResourceMemoEntry {
    generation: u64,
    path_ptr: usize,
    path_weak: Weak<Path>,
    value: ResourceMemoValue,
}

struct FrameResourceMemo {
    header: ResourceMemoHeader,
    generation: u64,
    evict: usize,
    slots: [Option<ResourceMemoEntry>; RESOURCE_MEMO_SLOTS],
}

impl FrameResourceMemo {
    fn new() -> Self {
        Self {
            header: ResourceMemoHeader::empty(),
            generation: 1,
            evict: 0,
            slots: std::array::from_fn(|_| None),
        }
    }

    #[inline]
    fn sync(&mut self, next: ResourceMemoHeader) {
        if !self.header.same_scope(&next)
            || next.loading_assets_len < self.header.loading_assets_len
        {
            self.generation = self.generation.wrapping_add(1);
            if self.generation == 0 {
                for slot in &mut self.slots {
                    *slot = None;
                }
                self.generation = 1;
            }
            self.header = next;
        } else if next.loading_assets_len > self.header.loading_assets_len {
            self.header.loading_assets_len = next.loading_assets_len;
        }
    }
}

struct PaintTrackEntry {
    generation: u64,
    path_ptr: usize,
    path_weak: Weak<Path>,
}

struct FramePaintTrackMemo {
    header: ResourceMemoHeader,
    generation: u64,
    evict: usize,
    slots: [Option<PaintTrackEntry>; RESOURCE_MEMO_SLOTS],
}

impl FramePaintTrackMemo {
    fn new() -> Self {
        Self {
            header: ResourceMemoHeader::empty(),
            generation: 1,
            evict: 0,
            slots: std::array::from_fn(|_| None),
        }
    }

    #[inline]
    fn sync(&mut self, next: ResourceMemoHeader) {
        if !self.header.same_scope(&next)
            || next.loading_assets_len < self.header.loading_assets_len
        {
            self.generation = self.generation.wrapping_add(1);
            if self.generation == 0 {
                for slot in &mut self.slots {
                    *slot = None;
                }
                self.generation = 1;
            }
            self.header = next;
        } else if next.loading_assets_len > self.header.loading_assets_len {
            self.header.loading_assets_len = next.loading_assets_len;
        }
    }
}

fn use_resource_image_memoized(
    resource: &Resource,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    if let Resource::Path(path) = resource {
        let header = ResourceMemoHeader::current(window, cx);
        let raw_ptr = Arc::as_ptr(path);
        let ptr = raw_ptr as *const () as usize;
        let base = ptr_slot(ptr);
        let cached = FRAME_RESOURCE_MEMO
            .try_with(|memo| {
                let mut memo = memo.borrow_mut();
                memo.sync(header);
                let generation = memo.generation;
                for probe in 0..RESOURCE_MEMO_PROBES {
                    let idx = (base + probe) & (RESOURCE_MEMO_SLOTS - 1);
                    if let Some(entry) = &memo.slots[idx]
                        && entry.generation == generation
                        && entry.path_ptr == ptr
                        && entry.path_weak.strong_count() > 0
                        && std::ptr::eq(entry.path_weak.as_ptr(), raw_ptr)
                    {
                        return match &entry.value {
                            ResourceMemoValue::Loaded(weak) => {
                                weak.upgrade().map(|img| Some(Ok(img)))
                            }
                            ResourceMemoValue::Pending => Some(None),
                        };
                    }
                }
                None
            })
            .ok()
            .flatten();
        if let Some(hit) = cached {
            return hit;
        }
        cx.track_resource_image(resource, window);
        let result = window.use_asset::<ImgResourceLoader>(resource, cx);
        let entry_value = match &result {
            Some(Ok(image)) => Some(ResourceMemoValue::Loaded(Arc::downgrade(image))),
            None => Some(ResourceMemoValue::Pending),
            Some(Err(_)) => None,
        };
        if let Some(value) = entry_value {
            let post_header = ResourceMemoHeader::current(window, cx);
            let _ = FRAME_RESOURCE_MEMO.try_with(|memo| {
                let mut memo = memo.borrow_mut();
                memo.sync(post_header);
                let generation = memo.generation;
                let mut target = None;
                for probe in 0..RESOURCE_MEMO_PROBES {
                    let idx = (base + probe) & (RESOURCE_MEMO_SLOTS - 1);
                    match &memo.slots[idx] {
                        None => {
                            target = Some(idx);
                            break;
                        }
                        Some(entry)
                            if entry.generation != generation
                                || entry.path_weak.strong_count() == 0
                                || (entry.path_ptr == ptr
                                    && std::ptr::eq(entry.path_weak.as_ptr(), raw_ptr)) =>
                        {
                            target = Some(idx);
                            break;
                        }
                        _ => {}
                    }
                }
                let idx = target.unwrap_or_else(|| {
                    let probe = memo.evict & (RESOURCE_MEMO_PROBES - 1);
                    memo.evict = memo.evict.wrapping_add(1);
                    (base + probe) & (RESOURCE_MEMO_SLOTS - 1)
                });
                memo.slots[idx] = Some(ResourceMemoEntry {
                    generation,
                    path_ptr: ptr,
                    path_weak: Arc::downgrade(path),
                    value,
                });
            });
        }
        return result;
    }
    cx.track_resource_image(resource, window);
    window.use_asset::<ImgResourceLoader>(resource, cx)
}

fn track_resource_image_paint_memoized(resource: &Resource, window: &Window, cx: &mut App) {
    if let Resource::Path(path) = resource {
        let header = ResourceMemoHeader::current(window, cx);
        let raw_ptr = Arc::as_ptr(path);
        let ptr = raw_ptr as *const () as usize;
        let base = ptr_slot(ptr);
        let already_tracked = FRAME_PAINT_TRACK_MEMO
            .try_with(|memo| {
                let mut memo = memo.borrow_mut();
                memo.sync(header);
                let generation = memo.generation;
                let mut free_slot = None;
                for probe in 0..RESOURCE_MEMO_PROBES {
                    let idx = (base + probe) & (RESOURCE_MEMO_SLOTS - 1);
                    match &memo.slots[idx] {
                        Some(entry)
                            if entry.generation == generation
                                && entry.path_ptr == ptr
                                && entry.path_weak.strong_count() > 0
                                && std::ptr::eq(entry.path_weak.as_ptr(), raw_ptr) =>
                        {
                            return true;
                        }
                        None if free_slot.is_none() => free_slot = Some(idx),
                        Some(entry)
                            if free_slot.is_none()
                                && (entry.generation != generation
                                    || entry.path_weak.strong_count() == 0) =>
                        {
                            free_slot = Some(idx);
                        }
                        _ => {}
                    }
                }
                let idx = free_slot.unwrap_or_else(|| {
                    let probe = memo.evict & (RESOURCE_MEMO_PROBES - 1);
                    memo.evict = memo.evict.wrapping_add(1);
                    (base + probe) & (RESOURCE_MEMO_SLOTS - 1)
                });
                memo.slots[idx] = Some(PaintTrackEntry {
                    generation,
                    path_ptr: ptr,
                    path_weak: Arc::downgrade(path),
                });
                false
            })
            .unwrap_or(false);
        if already_tracked {
            return;
        }
    }
    cx.track_resource_image(resource, window);
}

impl From<&Path> for ImageSource {
    fn from(value: &Path) -> Self {
        Self::Resource(Resource::Path(intern_path_ref(value)))
    }
}

impl From<Arc<Path>> for ImageSource {
    fn from(value: Arc<Path>) -> Self {
        Self::Resource(value.into())
    }
}

impl From<PathBuf> for ImageSource {
    fn from(value: PathBuf) -> Self {
        Self::Resource(Resource::Path(intern_path_buf(value)))
    }
}

impl From<Arc<RenderImage>> for ImageSource {
    fn from(value: Arc<RenderImage>) -> Self {
        Self::Render(value)
    }
}

impl From<Arc<Image>> for ImageSource {
    fn from(value: Arc<Image>) -> Self {
        Self::Image(value)
    }
}

impl<F> From<F> for ImageSource
where
    F: Fn(&mut Window, &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> + 'static,
{
    fn from(value: F) -> Self {
        Self::Custom(Arc::new(value))
    }
}

struct ImageCallbacks {
    loading: Option<Box<dyn Fn() -> AnyElement>>,
    fallback: Option<Box<dyn Fn() -> AnyElement>>,
}

#[allow(missing_docs)]
pub struct ImageStyle {
    grayscale: bool,
    object_fit: ObjectFit,
    callbacks: Option<Box<ImageCallbacks>>,
}

impl Default for ImageStyle {
    fn default() -> Self {
        Self {
            grayscale: false,
            object_fit: ObjectFit::Contain,
            callbacks: None,
        }
    }
}

impl ImageStyle {
    #[inline]
    fn loading(&self) -> Option<&dyn Fn() -> AnyElement> {
        self.callbacks.as_deref()?.loading.as_deref()
    }

    #[inline]
    fn fallback(&self) -> Option<&dyn Fn() -> AnyElement> {
        self.callbacks.as_deref()?.fallback.as_deref()
    }

    fn callbacks_mut(&mut self) -> &mut ImageCallbacks {
        self.callbacks.get_or_insert_with(|| {
            Box::new(ImageCallbacks {
                loading: None,
                fallback: None,
            })
        })
    }
}

#[allow(missing_docs)]
pub trait StyledImage: Sized {
    fn image_style(&mut self) -> &mut ImageStyle;

    fn grayscale(mut self, grayscale: bool) -> Self {
        self.image_style().grayscale = grayscale;
        self
    }

    fn object_fit(mut self, object_fit: ObjectFit) -> Self {
        self.image_style().object_fit = object_fit;
        self
    }

    fn with_fallback(mut self, fallback: impl Fn() -> AnyElement + 'static) -> Self {
        self.image_style().callbacks_mut().fallback = Some(Box::new(fallback));
        self
    }

    fn with_loading(mut self, loading: impl Fn() -> AnyElement + 'static) -> Self {
        self.image_style().callbacks_mut().loading = Some(Box::new(loading));
        self
    }
}

impl StyledImage for Img {
    fn image_style(&mut self) -> &mut ImageStyle {
        &mut self.style
    }
}

impl StyledImage for Stateful<Img> {
    fn image_style(&mut self) -> &mut ImageStyle {
        &mut self.element.style
    }
}

thread_local! {
    #[allow(clippy::vec_box)]
    static IMG_STYLES: RefCell<Vec<Box<StyleRefinement>>> =
        const { RefCell::new(Vec::new()) };
}

fn take_img_style() -> Box<StyleRefinement> {
    IMG_STYLES
        .try_with(|styles| styles.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_else(|| Box::new(StyleRefinement::empty_tracked()))
}

fn recycle_img_style(mut style: Box<StyleRefinement>) {
    let _ = IMG_STYLES.try_with(|styles| {
        let mut styles = styles.borrow_mut();
        if styles.len() < 1024 {
            style.clear_fast();
            styles.push(style);
        }
    });
}

struct PooledImgStyle(Option<Box<StyleRefinement>>);

impl PooledImgStyle {
    fn new() -> Self {
        Self(Some(take_img_style()))
    }

    fn take(&mut self) -> Option<Box<StyleRefinement>> {
        self.0.take()
    }
}

impl Deref for PooledImgStyle {
    type Target = StyleRefinement;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.0.as_deref().unwrap()
    }
}

impl DerefMut for PooledImgStyle {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_deref_mut().unwrap()
    }
}

impl Drop for PooledImgStyle {
    fn drop(&mut self) {
        if let Some(style) = self.0.take() {
            recycle_img_style(style);
        }
    }
}

fn new_img_interactivity(
    base_style: Box<StyleRefinement>,
    #[cfg(any(feature = "inspector", debug_assertions))] source_location: Option<
        &'static core::panic::Location<'static>,
    >,
) -> Box<Interactivity> {
    Box::new(Interactivity {
        element_id: None,
        active: None,
        hovered: None,
        tooltip_id: None,
        content_size: Default::default(),
        key_context: None,
        focusable: false,
        tracked_focus_handle: None,
        tracked_scroll_handle: None,
        scroll_anchor: Default::default(),
        scroll_offset: None,
        ongoing_scroll: None,
        group: None,
        base_style,
        focus_style: None,
        in_focus_style: None,
        focus_visible_style: None,
        hover_style: None,
        group_hover_style: Default::default(),
        active_style: None,
        group_active_style: Default::default(),
        drag_over_styles: Default::default(),
        group_drag_over_styles: Default::default(),
        prepainted_transform: Default::default(),
        scroll_max: Default::default(),
        mouse_down_listeners: Default::default(),
        mouse_up_listeners: Default::default(),
        mouse_pressure_listeners: Default::default(),
        mouse_move_listeners: Default::default(),
        mouse_exit_listeners: Default::default(),
        file_drop_exit_listeners: Default::default(),
        scroll_listeners: Default::default(),
        pinch_listeners: Default::default(),
        back_gesture_listeners: Default::default(),
        key_down_listeners: Default::default(),
        key_up_listeners: Default::default(),
        modifiers_changed_listeners: Default::default(),
        action_listeners: Default::default(),
        drop_listeners: Default::default(),
        can_drop_predicate: Default::default(),
        click_listeners: Default::default(),
        aux_click_listeners: Default::default(),
        drag_listener: Default::default(),
        hover_listener: Default::default(),
        hover_listener_mode: Default::default(),
        tooltip_builder: Default::default(),
        tooltip_show_delay: None,
        window_control: None,
        hitbox_behavior: Default::default(),
        tab_index: None,
        tab_group: false,
        tab_stop: false,
        a11y_action_listeners: Default::default(),
        a11y_synthetic_children: Default::default(),
        report_active_descendant_focus: false,
        override_role: None,
        aria: Default::default(),
        #[cfg(any(feature = "inspector", debug_assertions))]
        source_location,
        #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
        debug_selector: None,
    })
}

fn flush_fast_size(fast_size: &mut Size<Option<Length>>, style: &mut StyleRefinement) {
    if fast_size.width.is_some() || fast_size.height.is_some() {
        style.present |= crate::style::STYLE_BIT_SIZE;
        if let Some(width) = fast_size.width.take() {
            style.size.width = Some(width);
        }
        if let Some(height) = fast_size.height.take() {
            style.size.height = Some(height);
        }
    }
}

fn apply_image_size(style: &mut Style, image_size: Size<Pixels>, window: &Window) {
    if style.aspect_ratio.is_none() {
        style.aspect_ratio = Some(image_size.width / image_size.height);
    }

    if let Length::Auto = style.size.width {
        style.size.width = match style.size.height {
            Length::Definite(DefiniteLength::Absolute(abs_length)) => {
                let height_px = abs_length.to_pixels(window.current_rem_size());
                Length::Definite(px(image_size.width.0 * height_px.0 / image_size.height.0).into())
            }
            _ => Length::Definite(image_size.width.into()),
        };
    }

    if let Length::Auto = style.size.height {
        style.size.height = match style.size.width {
            Length::Definite(DefiniteLength::Absolute(abs_length)) => {
                let width_px = abs_length.to_pixels(window.current_rem_size());
                Length::Definite(px(image_size.height.0 * width_px.0 / image_size.width.0).into())
            }
            _ => Length::Definite(image_size.height.into()),
        };
    }
}

#[allow(missing_docs)]
pub struct Img {
    source: ImageSource,
    style: ImageStyle,
    image_cache: Option<Box<AnyImageCache>>,
    fast_size: Size<Option<Length>>,
    base_style: Option<PooledImgStyle>,
    interactivity: Option<Box<Interactivity>>,
    #[cfg(any(feature = "inspector", debug_assertions))]
    source_location: Option<&'static core::panic::Location<'static>>,
}

impl Drop for Img {
    fn drop(&mut self) {
        let Some(interactivity) = self.interactivity.take() else {
            return;
        };
        let _ = IMG_STYLES.try_with(|styles| {
            let mut styles = styles.borrow_mut();
            for mut style in
                std::iter::once(interactivity.base_style).chain(interactivity.hover_style)
            {
                if styles.len() < 1024 {
                    style.clear_fast();
                    styles.push(style);
                }
            }
        });
    }
}

#[allow(missing_docs)]
#[track_caller]
pub fn img(source: impl Into<ImageSource>) -> Img {
    Img {
        source: source.into(),
        style: ImageStyle::default(),
        image_cache: None,
        fast_size: Size {
            width: None,
            height: None,
        },
        base_style: None,
        interactivity: None,
        #[cfg(any(feature = "inspector", debug_assertions))]
        source_location: Some(core::panic::Location::caller()),
    }
}

impl Img {
    pub(crate) fn is_pure_render_source(&self) -> bool {
        matches!(self.source, ImageSource::Render(_))
            && self.style.fallback().is_none()
            && self.style.loading().is_none()
    }

    #[inline(always)]
    pub(crate) fn fast_size_only(&self) -> Option<Size<Option<Length>>> {
        if self.interactivity.is_none() && self.base_style.is_none() {
            Some(self.fast_size)
        } else {
            None
        }
    }

    #[inline(always)]
    pub(crate) fn existing_base_style(&self) -> Option<&StyleRefinement> {
        if let Some(interactivity) = self.interactivity.as_deref() {
            Some(&interactivity.base_style)
        } else {
            self.base_style.as_deref()
        }
    }

    #[inline(always)]
    pub(crate) fn existing_interactivity(&self) -> Option<&Interactivity> {
        self.interactivity.as_deref()
    }

    #[allow(missing_docs)]
    pub fn extensions() -> &'static [&'static str] {
        &[
            "avif", "jpg", "jpeg", "png", "gif", "webp", "tif", "tiff", "tga", "dds", "bmp", "ico",
            "hdr", "exr", "pbm", "pam", "ppm", "pgm", "ff", "farbfeld", "qoi", "svg",
        ]
    }

    #[allow(missing_docs)]
    #[inline]
    pub fn image_cache<I: ImageCache>(mut self, image_cache: &Entity<I>) -> Self {
        self.image_cache = Some(Box::new(image_cache.clone().into()));
        self
    }

    #[inline]
    fn ensure_base_style(&mut self, tracked: bool) -> &mut StyleRefinement {
        if let Some(interactivity) = self.interactivity.as_mut() {
            if !tracked {
                interactivity.base_style.present = crate::style::STYLE_MASK_ALL;
            }
            return &mut interactivity.base_style;
        }
        let base_style = self.base_style.get_or_insert_with(PooledImgStyle::new);
        flush_fast_size(&mut self.fast_size, base_style);
        if !tracked {
            base_style.present = crate::style::STYLE_MASK_ALL;
        }
        base_style
    }

    #[inline]
    fn ensure_interactivity(&mut self) -> &mut Interactivity {
        if self.interactivity.is_none() {
            let mut base_style = self
                .base_style
                .take()
                .and_then(|mut pooled| pooled.take())
                .unwrap_or_else(take_img_style);
            flush_fast_size(&mut self.fast_size, &mut base_style);
            self.interactivity = Some(new_img_interactivity(
                base_style,
                #[cfg(any(feature = "inspector", debug_assertions))]
                self.source_location,
            ));
        }
        self.interactivity.as_deref_mut().unwrap()
    }

    #[inline]
    fn is_plain(
        &self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &Window,
        cx: &App,
    ) -> bool {
        global_id.is_none()
            && inspector_id.is_none()
            && self.interactivity.is_none()
            && self.base_style.is_none()
            && !window.is_inspector_picking(cx)
    }
}

impl Deref for Stateful<Img> {
    type Target = Img;

    fn deref(&self) -> &Self::Target {
        &self.element
    }
}

impl DerefMut for Stateful<Img> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.element
    }
}

struct ImgState {
    frame_index: usize,
    last_frame_time: Option<Instant>,
    started_loading: Option<(Instant, Task<()>)>,
}

#[allow(missing_docs)]
pub struct ImgLayoutState {
    frame_index: usize,
    replacement: Option<AnyElement>,
    resolved: Option<Arc<RenderImage>>,
}

#[inline]
fn resolve_source_in_layout(
    source: &ImageSource,
    explicit_cache: Option<&AnyImageCache>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    match source {
        ImageSource::Render(data) => Some(Ok(data.clone())),
        ImageSource::Resource(resource) => {
            if let Some(cache) = explicit_cache {
                cache.load(resource, window, cx)
            } else if let Some(cache) = window.image_cache_stack.last().cloned() {
                cache.load(resource, window, cx)
            } else {
                use_resource_image_memoized(resource, window, cx)
            }
        }
        ImageSource::Custom(loading_fn) => loading_fn(window, cx),
        ImageSource::Image(data) => {
            cx.track_image(data, window.window_handle().window_id());
            window.use_asset::<AssetLogger<ImageDecoder>>(data, cx)
        }
    }
}

#[inline]
fn should_cull_image_paint(bounds: Bounds<Pixels>, window: &Window) -> bool {
    !window.next_frame.scene.effects_active()
        && (bounds.size.width <= Pixels::ZERO
            || bounds.size.height <= Pixels::ZERO
            || !bounds.intersects(&window.content_mask().bounds))
}

impl Element for Img {
    type RequestLayoutState = ImgLayoutState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity
            .as_ref()
            .and_then(|interactivity| interactivity.element_id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        #[cfg(any(feature = "inspector", debug_assertions))]
        return self
            .interactivity
            .as_ref()
            .and_then(|interactivity| interactivity.source_location())
            .or(self.source_location);

        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        return None;
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut layout_state = ImgLayoutState {
            frame_index: 0,
            replacement: None,
            resolved: None,
        };

        if self.is_plain(global_id, inspector_id, window, cx) {
            let mut image_size = None;
            let mut replacement_id = None;
            match resolve_source_in_layout(&self.source, self.image_cache.as_deref(), window, cx) {
                Some(Ok(data)) => {
                    image_size = Some(data.render_size(0));
                    if !matches!(self.source, ImageSource::Custom(_) | ImageSource::Render(_)) {
                        layout_state.resolved = Some(data);
                    }
                }
                Some(Err(_)) => {
                    if let Some(fallback) = self.style.fallback() {
                        let mut element = fallback();
                        replacement_id = Some(element.request_layout(window, cx));
                        layout_state.replacement = Some(element);
                    }
                }
                None => {}
            }
            let children = replacement_id.as_slice();
            let fast_size = self.fast_size;
            let layout_id = PLAIN_IMG_STYLE.with_borrow_mut(|style| {
                style.size.width = fast_size.width.unwrap_or(Length::Auto);
                style.size.height = fast_size.height.unwrap_or(Length::Auto);
                style.aspect_ratio = None;
                if let Some(image_size) = image_size {
                    apply_image_size(style, image_size, window);
                }
                crate::fast::layout::request_layout(window, style, children)
            });
            return (layout_id, layout_state);
        }

        let _ = self.ensure_interactivity();
        let source = &self.source;
        let image_style = &self.style;
        let explicit_cache = self.image_cache.as_deref();
        let interactivity = self.interactivity.as_deref_mut().unwrap();

        if global_id.is_none()
            && let ImageSource::Render(data) = source
        {
            let image_size = data.render_size(0);
            let layout_id = interactivity.request_layout(
                None,
                inspector_id,
                window,
                cx,
                |mut style, window, cx| {
                    apply_image_size(&mut style, image_size, window);
                    window.request_layout(style, None, cx)
                },
            );
            return (layout_id, layout_state);
        }

        window.with_optional_element_state(global_id, |state, window| {
            let mut state = state.map(|state| {
                state.unwrap_or(ImgState {
                    frame_index: 0,
                    last_frame_time: None,
                    started_loading: None,
                })
            });

            let mut frame_index = state.as_ref().map(|state| state.frame_index).unwrap_or(0);

            let layout_id = interactivity.request_layout(
                global_id,
                inspector_id,
                window,
                cx,
                |mut style, window, cx| {
                    let mut replacement_id = None;

                    match resolve_source_in_layout(source, explicit_cache, window, cx) {
                        Some(Ok(data)) => {
                            let frame_count = data.frame_count();
                            let max_frame_index = frame_count.saturating_sub(1);

                            if let Some(state) = &mut state {
                                state.frame_index = state.frame_index.min(max_frame_index);
                                if frame_count > 1 && !cx.reduce_motion() {
                                    if window.is_window_active() {
                                        let current_time = Instant::now();
                                        if let Some(last_frame_time) = state.last_frame_time {
                                            let elapsed = current_time - last_frame_time;
                                            let frame_duration =
                                                Duration::from(data.delay(state.frame_index));

                                            if elapsed >= frame_duration {
                                                state.frame_index =
                                                    (state.frame_index + 1) % frame_count;
                                                state.last_frame_time =
                                                    Some(current_time - (elapsed - frame_duration));
                                            }
                                        } else {
                                            state.last_frame_time = Some(current_time);
                                        }
                                    } else {
                                        state.last_frame_time = None;
                                    }
                                } else {
                                    state.last_frame_time = None;
                                }
                                state.started_loading = None;
                                frame_index = state.frame_index;
                            }

                            let image_size = data.render_size(frame_index);
                            apply_image_size(&mut style, image_size, window);

                            if global_id.is_some()
                                && data.frame_count() > 1
                                && window.is_window_active()
                                && !cx.reduce_motion()
                            {
                                window.request_animation_frame();
                            }

                            if !matches!(source, ImageSource::Custom(_) | ImageSource::Render(_)) {
                                layout_state.resolved = Some(data);
                            }
                        }
                        Some(_err) => {
                            if let Some(fallback) = image_style.fallback() {
                                let mut element = fallback();
                                replacement_id = Some(element.request_layout(window, cx));
                                layout_state.replacement = Some(element);
                            }
                            if let Some(state) = &mut state {
                                state.started_loading = None;
                            }
                        }
                        None => {
                            if let Some(state) = &mut state {
                                if let Some((started_loading, _)) = state.started_loading {
                                    if started_loading.elapsed() > LOADING_DELAY
                                        && let Some(loading) = image_style.loading()
                                    {
                                        let mut element = loading();
                                        replacement_id = Some(element.request_layout(window, cx));
                                        layout_state.replacement = Some(element);
                                    }
                                } else {
                                    let current_view = window.current_view();
                                    let task = window.spawn(cx, async move |cx| {
                                        cx.background_executor().timer(LOADING_DELAY).await;
                                        cx.update(move |_, cx| {
                                            cx.notify(current_view);
                                        })
                                        .ok();
                                    });
                                    state.started_loading = Some((Instant::now(), task));
                                }
                            }
                        }
                    }

                    window.request_layout(style, replacement_id, cx)
                },
            );

            layout_state.frame_index = frame_index;

            ((layout_id, layout_state), state)
        })
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if self.is_plain(global_id, inspector_id, window, cx) {
            if let Some(replacement) = &mut request_layout.replacement {
                replacement.prepaint(window, cx);
            }
            return None;
        }
        let interactivity = self.ensure_interactivity();
        interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            bounds.size,
            window,
            cx,
            |_, _, hitbox, window, cx| {
                if let Some(replacement) = &mut request_layout.replacement {
                    replacement.prepaint(window, cx);
                }

                hitbox
            },
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_plain(global_id, inspector_id, window, cx) {
            if let ImageSource::Resource(resource) = &self.source
                && self.image_cache.is_none()
                && window.image_cache_stack.is_empty()
            {
                track_resource_image_paint_memoized(resource, window, cx);
            }
            let resolved = match &self.source {
                ImageSource::Render(data) => Some(data.clone()),
                ImageSource::Custom(loading_fn) => loading_fn(window, cx).and_then(Result::ok),
                ImageSource::Resource(_) | ImageSource::Image(_) => layout_state.resolved.take(),
            };
            if let Some(data) = resolved {
                if data.frame_count() == 0 || should_cull_image_paint(bounds, window) {
                    return;
                }
                let new_bounds = self
                    .style
                    .object_fit
                    .get_bounds(bounds, data.size(layout_state.frame_index));
                window
                    .paint_image(
                        bounds,
                        new_bounds,
                        Corners::default(),
                        data,
                        layout_state.frame_index,
                        self.style.grayscale,
                    )
                    .log_err();
            } else if let Some(replacement) = &mut layout_state.replacement {
                replacement.paint(window, cx);
            }
            return;
        }

        let _ = self.ensure_interactivity();
        let source = &self.source;
        let image_style = &self.style;
        let has_explicit_cache = self.image_cache.is_some();
        let interactivity = self.interactivity.as_deref_mut().unwrap();
        interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |style, window, cx| {
                if let ImageSource::Resource(resource) = source
                    && !has_explicit_cache
                    && window.image_cache_stack.is_empty()
                {
                    track_resource_image_paint_memoized(resource, window, cx);
                }
                let resolved = match source {
                    ImageSource::Render(data) => Some(data.clone()),
                    ImageSource::Custom(loading_fn) => loading_fn(window, cx).and_then(Result::ok),
                    ImageSource::Resource(_) | ImageSource::Image(_) => {
                        layout_state.resolved.take()
                    }
                };
                if let Some(data) = resolved {
                    if data.frame_count() == 0 || should_cull_image_paint(bounds, window) {
                        return;
                    }
                    let new_bounds = image_style
                        .object_fit
                        .get_bounds(bounds, data.size(layout_state.frame_index));
                    let corner_radii = style.corner_radii.to_pixels(window.current_rem_size());
                    window
                        .paint_image(
                            bounds,
                            new_bounds,
                            corner_radii,
                            data,
                            layout_state.frame_index,
                            image_style.grayscale,
                        )
                        .log_err();
                } else if let Some(replacement) = &mut layout_state.replacement {
                    replacement.paint(window, cx);
                }
            },
        )
    }
}

impl Styled for Img {
    #[inline]
    fn style(&mut self) -> &mut StyleRefinement {
        self.ensure_base_style(false)
    }

    #[inline]
    fn style_with_mask(&mut self, mask: u32) -> &mut StyleRefinement {
        let style = self.ensure_base_style(true);
        style.present |= mask;
        style
    }

    #[inline(always)]
    fn w(mut self, length: impl Clone + Into<Length>) -> Self {
        let len = length.into();
        if self.interactivity.is_none() && self.base_style.is_none() {
            self.fast_size.width = Some(len);
        } else {
            let style = self.ensure_base_style(true);
            style.present |= crate::style::STYLE_BIT_SIZE;
            style.size.width = Some(len);
        }
        self
    }

    #[inline(always)]
    fn h(mut self, length: impl Clone + Into<Length>) -> Self {
        let len = length.into();
        if self.interactivity.is_none() && self.base_style.is_none() {
            self.fast_size.height = Some(len);
        } else {
            let style = self.ensure_base_style(true);
            style.present |= crate::style::STYLE_BIT_SIZE;
            style.size.height = Some(len);
        }
        self
    }

    #[inline(always)]
    fn size(mut self, length: impl Clone + Into<Length>) -> Self {
        let len = length.into();
        if self.interactivity.is_none() && self.base_style.is_none() {
            self.fast_size.width = Some(len);
            self.fast_size.height = Some(len);
        } else {
            let style = self.ensure_base_style(true);
            style.present |= crate::style::STYLE_BIT_SIZE;
            style.size.width = Some(len);
            style.size.height = Some(len);
        }
        self
    }

    #[inline(always)]
    fn w_full(self) -> Self {
        self.w(relative(1.))
    }

    #[inline(always)]
    fn h_full(self) -> Self {
        self.h(relative(1.))
    }

    #[inline(always)]
    fn size_full(self) -> Self {
        self.size(relative(1.))
    }

    #[inline(always)]
    fn w_auto(self) -> Self {
        self.w(Length::Auto)
    }

    #[inline(always)]
    fn h_auto(self) -> Self {
        self.h(Length::Auto)
    }

    #[inline(always)]
    fn size_auto(self) -> Self {
        self.size(Length::Auto)
    }
}

impl InteractiveElement for Img {
    fn interactivity(&mut self) -> &mut Interactivity {
        let interactivity = self.ensure_interactivity();
        interactivity.base_style.present = crate::style::STYLE_MASK_ALL;
        interactivity
    }
}

impl StatefulInteractiveElement for Img {}

impl ImageSource {
    pub(crate) fn use_data(
        &self,
        cache: Option<AnyImageCache>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        match self {
            ImageSource::Resource(resource) => {
                if let Some(cache) = cache {
                    cache.load(resource, window, cx)
                } else {
                    use_resource_image_memoized(resource, window, cx)
                }
            }
            ImageSource::Custom(loading_fn) => loading_fn(window, cx),
            ImageSource::Render(data) => Some(Ok(data.to_owned())),
            ImageSource::Image(data) => {
                cx.track_image(data, window.window_handle().window_id());
                window.use_asset::<AssetLogger<ImageDecoder>>(data, cx)
            }
        }
    }

    pub(crate) fn get_data(
        &self,
        cache: Option<AnyImageCache>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        match self {
            ImageSource::Resource(resource) => {
                if let Some(cache) = cache {
                    cache.load(resource, window, cx)
                } else {
                    cx.track_resource_image(resource, window);
                    window.get_asset::<ImgResourceLoader>(resource, cx)
                }
            }
            ImageSource::Custom(loading_fn) => loading_fn(window, cx),
            ImageSource::Render(data) => Some(Ok(data.to_owned())),
            ImageSource::Image(data) => {
                cx.track_image(data, window.window_handle().window_id());
                window.get_asset::<AssetLogger<ImageDecoder>>(data, cx)
            }
        }
    }

    /// Remove this image source from the asset system
    pub fn remove_asset(&self, cx: &mut App) {
        bump_resource_memo_epoch();
        match self {
            ImageSource::Resource(resource) => {
                cx.remove_asset::<ImgResourceLoader>(resource);
            }
            ImageSource::Custom(_) | ImageSource::Render(_) => {}
            ImageSource::Image(data) => cx.remove_asset::<AssetLogger<ImageDecoder>>(data),
        }
    }

    #[allow(missing_docs)]
    pub fn take_resource_asset(resource: &Resource, cx: &mut App) -> Option<Arc<RenderImage>> {
        bump_resource_memo_epoch();
        cx.take_asset::<ImgResourceLoader>(resource)
            .and_then(Result::ok)
    }

    /// Check whether this image source is present in the asset system (loading
    /// or loaded), without fetching it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_asset_cached(&self, cx: &App) -> bool {
        match self {
            ImageSource::Resource(resource) => cx.has_asset::<ImgResourceLoader>(resource),
            ImageSource::Custom(_) | ImageSource::Render(_) => false,
            ImageSource::Image(data) => cx.has_asset::<AssetLogger<ImageDecoder>>(data),
        }
    }
}

#[derive(Clone)]
pub(crate) enum ImageDecoder {}

impl Asset for ImageDecoder {
    type Source = Arc<Image>;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move { source.to_image_data(renderer).map_err(Into::into) }
    }
}

/// An image loader for the GPUI asset system
#[derive(Clone)]
pub enum ImageAssetLoader {}

impl Asset for ImageAssetLoader {
    type Source = Resource;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let client = cx.http_client();
        // TODO: Can we make SVGs always rescale?
        // let scale_factor = cx.scale_factor();
        let svg_renderer = cx.svg_renderer();
        let asset_source = cx.asset_source().clone();
        async move {
            #[cfg(test)]
            let decode_path = match &source {
                Resource::Path(path) => Some(path.to_path_buf()),
                _ => None,
            };
            let bytes: std::borrow::Cow<'static, [u8]> = match source {
                Resource::Path(path) => read_local_image(&path, MAX_LOCAL_IMAGE_BYTES)?.into(),
                Resource::Uri(uri) => fetch_remote_image(client, &uri, MAX_REMOTE_IMAGE_BYTES)
                    .await?
                    .into(),
                Resource::Embedded(path) => {
                    let data = asset_source.load(&path).ok().flatten();
                    if let Some(data) = data {
                        data
                    } else {
                        return Err(ImageCacheError::Asset(
                            format!("Embedded resource not found: {}", path).into(),
                        ));
                    }
                }
            };

            #[cfg(test)]
            if let Some(path) = decode_path {
                *PATH_DECODE_COUNTS.lock().entry(path).or_insert(0) += 1;
            }
            if let Ok(format) = image::guess_format(&bytes) {
                let data = match format {
                    ImageFormat::Gif => decode_gif_image(&bytes)?,
                    ImageFormat::WebP => decode_webp_image(&bytes)?,
                    _ => decode_static_image(&bytes, format)?,
                };

                Ok(Arc::new(RenderImage::new(data)))
            } else {
                svg_renderer
                    .render_single_frame(&bytes, 1.0)
                    .map_err(Into::into)
            }
        }
    }
}

fn read_local_image(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ImageCacheError> {
    let too_large = || {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!(
                "image file {} exceeds the limit of {max_bytes} bytes",
                path.display()
            ),
        )
    };

    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("image path {} is not a regular file", path.display()),
        )
        .into());
    }
    if metadata.len() > max_bytes {
        return Err(too_large().into());
    }

    let file = fs::File::open(path)?;
    let bytes = read_at_most(file, max_bytes, metadata.len() as usize)?.ok_or_else(too_large)?;
    Ok(bytes)
}

fn read_at_most(
    reader: impl io::Read,
    max_bytes: u64,
    capacity: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::with_capacity(capacity);
    reader.take(max_bytes + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max_bytes).then_some(bytes))
}

async fn fetch_remote_image(
    client: Arc<dyn HttpClient>,
    uri: &SharedUri,
    max_bytes: u64,
) -> Result<Vec<u8>, ImageCacheError> {
    use anyhow::Context as _;

    let too_large = || {
        ImageCacheError::from(anyhow!(
            "image at {uri} exceeds the limit of {max_bytes} bytes"
        ))
    };

    let request = Request::get(uri.as_ref())
        .follow_redirects(RedirectPolicy::FollowAll)
        .timeout(REMOTE_IMAGE_TIMEOUT)
        .body(AsyncBody::default())
        .with_context(|| format!("building image request for {uri:?}"))?;
    let mut response = client
        .send(request)
        .await
        .with_context(|| format!("loading image asset from {uri:?}"))?;

    if !response.status().is_success() {
        let mut body = Vec::new();
        response
            .body_mut()
            .take(MAX_ERROR_BODY_BYTES)
            .read_to_end(&mut body)
            .await?;
        let mut body = String::from_utf8_lossy(&body).into_owned();
        let first_line = body.lines().next().unwrap_or("").trim_end();
        body.truncate(first_line.len());
        return Err(ImageCacheError::BadStatus {
            uri: uri.clone(),
            status: response.status(),
            body,
        });
    }

    let content_length = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if content_length.is_some_and(|length| length > max_bytes) {
        return Err(too_large());
    }

    let mut body = Vec::new();
    response
        .body_mut()
        .take(max_bytes + 1)
        .read_to_end(&mut body)
        .await?;
    if body.len() as u64 > max_bytes {
        return Err(too_large());
    }
    Ok(body)
}

/// An error that can occur when interacting with the image cache.
#[derive(Debug, Error, Clone)]
pub enum ImageCacheError {
    /// Some other kind of error occurred
    #[error("error: {0}")]
    Other(#[from] Arc<anyhow::Error>),
    /// An error that occurred while reading the image from disk.
    #[error("IO error: {0}")]
    Io(Arc<std::io::Error>),
    /// An error that occurred while processing an image.
    #[error("unexpected http status for {uri}: {status}, body: {body}")]
    BadStatus {
        /// The URI of the image.
        uri: SharedUri,
        /// The HTTP status code.
        status: http_client::StatusCode,
        /// The HTTP response body.
        body: String,
    },
    /// An error that occurred while processing an asset.
    #[error("asset error: {0}")]
    Asset(SharedString),
    /// An error that occurred while processing an image.
    #[error("image error: {0}")]
    Image(Arc<ImageError>),
    /// An error that occurred while processing an SVG.
    #[error("svg error: {0}")]
    Usvg(Arc<usvg::Error>),
}

impl From<anyhow::Error> for ImageCacheError {
    fn from(value: anyhow::Error) -> Self {
        Self::Other(Arc::new(value))
    }
}

impl From<io::Error> for ImageCacheError {
    fn from(value: io::Error) -> Self {
        Self::Io(Arc::new(value))
    }
}

impl From<usvg::Error> for ImageCacheError {
    fn from(value: usvg::Error) -> Self {
        Self::Usvg(Arc::new(value))
    }
}

impl From<image::ImageError> for ImageCacheError {
    fn from(value: image::ImageError) -> Self {
        Self::Image(Arc::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IntoElement, ParentElement as _, TestAppContext, canvas, div, point, px, size};
    use image::{Frame, ImageBuffer, Rgba};
    use smallvec::SmallVec;

    const TEST_IMG_ID: &str = "test-img";

    fn test_image(frame_count: usize) -> Arc<RenderImage> {
        let frame = Frame::new(ImageBuffer::from_pixel(1, 1, Rgba([0, 0, 0, 0])));
        Arc::new(RenderImage::new(SmallVec::from_iter(
            (0..frame_count).map(|_| frame.clone()),
        )))
    }

    fn test_image_with_size(width: u32, height: u32) -> Arc<RenderImage> {
        let frame = Frame::new(ImageBuffer::from_pixel(width, height, Rgba([0, 0, 0, 0])));
        Arc::new(RenderImage::new(SmallVec::from_elem(frame, 1)))
    }

    /// Overwrites the cached `frame_index` of the sibling `img` during paint.
    fn seed_frame_index(frame_index: usize) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.with_global_id(TEST_IMG_ID.into(), |id, window| {
                    window.with_element_state::<ImgState, _>(id, |state, _| {
                        let mut state = state.expect("img state should be initialized");
                        state.frame_index = frame_index;
                        ((), state)
                    });
                });
            },
        )
    }

    #[gpui::test]
    fn a_dropped_image_leaves_an_idle_window_s_atlas_when_another_window_draws(
        cx: &mut TestAppContext,
    ) {
        use crate::AppContext as _;
        struct Shown(Option<Arc<RenderImage>>);
        impl crate::Render for Shown {
            fn render(&mut self, _: &mut Window, _: &mut crate::Context<Self>) -> impl IntoElement {
                div().children(
                    self.0
                        .clone()
                        .map(|image| img(ImageSource::Render(image)).size(px(20.))),
                )
            }
        }
        let image = test_image_with_size(4, 4);
        let mut probe = test_image(1);
        Arc::get_mut(&mut probe).unwrap().id = image.id;
        let drawing = cx.add_window(|_, _| Shown(None));
        let idle = cx.add_window({
            let image = image.clone();
            move |_, _| Shown(Some(image))
        });
        let draw = |handle: crate::WindowHandle<Shown>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        let uploaded = |handle: crate::WindowHandle<Shown>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, _| {
                window.has_image_atlas_entry(&probe)
            })
            .unwrap()
        };
        draw(idle, cx);
        assert!(uploaded(idle, cx));
        idle.update(cx, |shown, _, cx| {
            shown.0 = None;
            cx.notify();
        })
        .unwrap();
        draw(idle, cx);
        assert!(uploaded(idle, cx), "kept while the image is alive");
        drop(image);
        draw(drawing, cx);
        assert!(
            !uploaded(idle, cx),
            "another window's frame frees the tiles of an image the idle window no longer shows"
        );
    }

    #[gpui::test]
    fn a_window_still_showing_a_dropped_image_frees_it_on_its_next_own_draw(
        cx: &mut TestAppContext,
    ) {
        use crate::AppContext as _;
        struct Shown(Option<Arc<RenderImage>>);
        impl crate::Render for Shown {
            fn render(&mut self, _: &mut Window, _: &mut crate::Context<Self>) -> impl IntoElement {
                div().children(
                    self.0
                        .clone()
                        .map(|image| img(ImageSource::Render(image)).size(px(20.))),
                )
            }
        }
        let image = test_image_with_size(4, 4);
        let mut probe = test_image(1);
        Arc::get_mut(&mut probe).unwrap().id = image.id;
        let drawing = cx.add_window(|_, _| Shown(None));
        let showing = cx.add_window({
            let image = image.clone();
            move |_, _| Shown(Some(image))
        });
        let draw = |handle: crate::WindowHandle<Shown>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        let uploaded = |handle: crate::WindowHandle<Shown>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, _| {
                window.has_image_atlas_entry(&probe)
            })
            .unwrap()
        };
        draw(showing, cx);
        showing.update(cx, |shown, _, _| shown.0 = None).unwrap();
        drop(image);
        draw(drawing, cx);
        assert!(uploaded(showing, cx), "kept while its scene still shows it");
        showing.update(cx, |_, _, cx| cx.notify()).unwrap();
        draw(showing, cx);
        assert!(
            !uploaded(showing, cx),
            "freed on the first own draw that no longer shows it"
        );
    }

    #[gpui::test]
    fn resource_image_lives_until_the_last_window_stops_drawing_it(cx: &mut TestAppContext) {
        use crate::AppContext as _;
        struct Gallery(Option<ImageSource>);
        impl crate::Render for Gallery {
            fn render(&mut self, _: &mut Window, _: &mut crate::Context<Self>) -> impl IntoElement {
                div().children(self.0.clone().map(|source| img(source).size(px(20.))))
            }
        }
        let resource = Resource::from(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("examples/image/exif-orientation-rotate-180.jpg"),
        );
        let source = ImageSource::Resource(resource.clone());
        let first = cx.add_window(|_, _| Gallery(Some(source.clone())));
        let second = cx.add_window(|_, _| Gallery(Some(source.clone())));
        let draw = |handle: crate::WindowHandle<Gallery>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        draw(first, cx);
        assert!(cx.read(|cx| source.is_asset_cached(cx)), "first draw");
        draw(second, cx);
        assert!(cx.read(|cx| source.is_asset_cached(cx)), "second draw");
        cx.run_until_parked();
        assert!(cx.read(|cx| source.is_asset_cached(cx)), "loading");
        let image = cx
            .update(|cx| cx.fetch_asset::<ImgResourceLoader>(&resource))
            .unwrap()
            .unwrap();
        let weak = Arc::downgrade(&image);
        draw(first, cx);
        draw(second, cx);
        let mut probe = test_image(1);
        Arc::get_mut(&mut probe).unwrap().id = image.id;
        let uploaded = |handle: crate::WindowHandle<Gallery>, cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, _| {
                window.has_image_atlas_entry(&probe)
            })
            .unwrap()
        };
        assert!(uploaded(first, cx));
        assert!(uploaded(second, cx));
        drop(image);
        first
            .update(cx, |gallery, _, cx| {
                gallery.0 = None;
                cx.notify();
            })
            .unwrap();
        draw(first, cx);
        assert!(cx.read(|cx| source.is_asset_cached(cx)));
        second
            .update(cx, |gallery, _, cx| {
                gallery.0 = None;
                cx.notify();
            })
            .unwrap();
        draw(second, cx);
        assert!(!cx.read(|cx| source.is_asset_cached(cx)));
        assert!(weak.upgrade().is_none());
        assert!(!uploaded(second, cx));
        draw(first, cx);
        assert!(!uploaded(first, cx));
    }

    #[gpui::test]
    fn zero_frame_image_does_not_panic_on_paint(cx: &mut TestAppContext) {
        cx.add_empty_window()
            .draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
                img(ImageSource::Render(test_image(0))).into_any_element()
            });
    }

    #[gpui::test]
    fn image_object_fit_cover_crops_to_element_bounds(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();
        let image = test_image_with_size(200, 100);
        window.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
            img(ImageSource::Render(image.clone()))
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element()
        });
        let full_tile_bounds = window.update(|window, _| {
            window
                .rendered_frame
                .scene
                .polychrome_sprites
                .last()
                .expect("fill image should paint a sprite")
                .tile
                .bounds
        });

        window.draw(point(px(10.), px(20.)), size(px(100.), px(100.)), |_, _| {
            img(ImageSource::Render(image))
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        });

        let (rendered_bounds, rendered_tile_bounds, scale_factor) = window.update(|window, _| {
            let sprite = window
                .rendered_frame
                .scene
                .polychrome_sprites
                .last()
                .expect("cover image should paint a sprite");
            (sprite.bounds, sprite.tile.bounds, window.scale_factor())
        });
        assert_eq!(
            rendered_bounds,
            Bounds {
                origin: point(px(10.).scale(scale_factor), px(20.).scale(scale_factor)),
                size: size(px(100.).scale(scale_factor), px(100.).scale(scale_factor)),
            }
        );
        assert_eq!(
            (
                rendered_tile_bounds.origin.x.0 - full_tile_bounds.origin.x.0,
                rendered_tile_bounds.origin.y.0 - full_tile_bounds.origin.y.0,
                rendered_tile_bounds.size.width.0,
                rendered_tile_bounds.size.height.0,
            ),
            (50, 0, 100, 100),
        );
    }

    #[gpui::test]
    fn explicit_aspect_ratio_is_not_overridden_by_intrinsic_ratio(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();

        // A portrait image in a square container
        window.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
            div()
                .size(px(100.))
                .overflow_hidden()
                .child(
                    img(ImageSource::Render(test_image_with_size(100, 200)))
                        .size_full()
                        .aspect_square()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        });

        let (rendered_bounds, scale_factor) = window.update(|window, _| {
            let sprite = window
                .rendered_frame
                .scene
                .polychrome_sprites
                .last()
                .expect("contained image should paint a sprite");
            (sprite.bounds, window.scale_factor())
        });

        // The element stays 100x100, so the image is letterboxed horizontally
        assert_eq!(
            rendered_bounds,
            Bounds {
                origin: point(px(25.).scale(scale_factor), px(0.).scale(scale_factor)),
                size: size(px(50.).scale(scale_factor), px(100.).scale(scale_factor)),
            }
        );
    }

    #[gpui::test]
    fn image_object_fit_cover_clamps_corner_radii_to_visible_bounds(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();
        window.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
            img(ImageSource::Render(test_image_with_size(200, 100)))
                .size_full()
                .rounded(px(100.))
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        });

        let (corner_radius, expected_corner_radius) = window.update(|window, _| {
            (
                window
                    .rendered_frame
                    .scene
                    .polychrome_sprites
                    .last()
                    .map(|sprite| sprite.corner_radii.top_left),
                px(50.).scale(window.scale_factor()),
            )
        });
        assert_eq!(corner_radius, Some(expected_corner_radius));
    }

    #[gpui::test]
    fn stale_frame_index_is_clamped_when_image_changes(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();

        // Assert that a cached frame_index from a previous multi-frame image
        // does not cause an out-of-bounds panic when the image is replaced
        // with one that has fewer frames.
        window.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
            div()
                .child(img(ImageSource::Render(test_image(5))).id(TEST_IMG_ID))
                .child(seed_frame_index(4))
                .into_any_element()
        });
        window.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), |_, _| {
            img(ImageSource::Render(test_image(1)))
                .id(TEST_IMG_ID)
                .into_any_element()
        });
    }

    #[gpui::test]
    fn thousand_path_images_decode_ten_pngs_once_share_render_image_and_drop_cleanly(
        cx: &mut TestAppContext,
    ) {
        use crate::{AppContext as _, Render, RetainAllImageCache, image_cache};
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
        let dir_id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gpui-img-dedup-{}-{dir_id}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp png dir");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());

        let mut paths = Vec::with_capacity(10);
        for index in 0..10usize {
            let path = dir.join(format!("dashboard-{index}.png"));
            let rgba = image::RgbaImage::from_pixel(
                64,
                64,
                image::Rgba([(index * 23) as u8, (index * 47) as u8, 200, 255]),
            );
            rgba.save(&path).expect("write test png");
            paths.push(path);
        }

        assert!(std::mem::size_of::<Img>() <= 160);

        let sources: Vec<ImageSource> = paths.iter().cloned().map(ImageSource::from).collect();
        let repeated: Vec<ImageSource> = paths.iter().cloned().map(ImageSource::from).collect();
        for (first, second) in sources.iter().zip(repeated.iter()) {
            match (first, second) {
                (
                    ImageSource::Resource(Resource::Path(a)),
                    ImageSource::Resource(Resource::Path(b)),
                ) => assert!(Arc::ptr_eq(a, b)),
                _ => panic!("expected Resource::Path"),
            }
        }

        struct ThousandRows {
            paths: Vec<PathBuf>,
            show: bool,
        }
        impl Render for ThousandRows {
            fn render(&mut self, _: &mut Window, _: &mut crate::Context<Self>) -> impl IntoElement {
                let mut container = div().size_full().flex().flex_col();
                if self.show {
                    for row in 0..1000usize {
                        let path = self.paths[row % self.paths.len()].clone();
                        container = container.child(img(path).size(px(64.)));
                    }
                }
                container
            }
        }

        let window = cx.add_window(|window, _| {
            window.viewport_size = size(px(1000.), px(700.));
            ThousandRows {
                paths: paths.clone(),
                show: true,
            }
        });
        let any_window: crate::AnyWindowHandle = window.into();
        let entity = window.entity(cx).unwrap();
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };

        draw(cx);
        cx.run_until_parked();
        draw(cx);
        draw(cx);

        for path in &paths {
            let count = PATH_DECODE_COUNTS.lock().get(path).copied().unwrap_or(0);
            assert_eq!(count, 1, "expected 1 decode for {}", path.display());
        }

        let mut render_images = Vec::with_capacity(10);
        let mut weaks = Vec::with_capacity(10);
        for path in &paths {
            let resource = Resource::from(path.clone());
            let first = cx
                .update(|cx| cx.fetch_asset::<ImgResourceLoader>(&resource))
                .expect("asset loaded")
                .expect("decode ok");
            let second = cx
                .update(|cx| cx.fetch_asset::<ImgResourceLoader>(&resource))
                .expect("asset loaded")
                .expect("decode ok");
            assert!(Arc::ptr_eq(&first, &second));
            assert_eq!(first.id, second.id);
            weaks.push(Arc::downgrade(&first));
            render_images.push(first);
        }

        let probes: Vec<Arc<RenderImage>> = render_images
            .iter()
            .map(|image| {
                let mut probe = test_image(1);
                Arc::get_mut(&mut probe).unwrap().id = image.id;
                probe
            })
            .collect();
        drop(render_images);
        drop(sources);
        drop(repeated);

        let visible_uploaded = cx
            .update_window(any_window, |_, window, _| {
                window.has_image_atlas_entry(&probes[0])
            })
            .unwrap();
        assert!(visible_uploaded);

        entity.update(cx, |this, cx| {
            this.show = false;
            cx.notify();
        });
        draw(cx);

        for (index, path) in paths.iter().enumerate() {
            let source = ImageSource::from(path.clone());
            assert!(!cx.read(|cx| source.is_asset_cached(cx)));
            assert!(weaks[index].upgrade().is_none());
            let still_uploaded = cx
                .update_window(any_window, |_, window, _| {
                    window.has_image_atlas_entry(&probes[index])
                })
                .unwrap();
            assert!(!still_uploaded);
        }

        struct CachedRows {
            cache: Entity<RetainAllImageCache>,
            paths: Vec<PathBuf>,
        }
        impl Render for CachedRows {
            fn render(&mut self, _: &mut Window, _: &mut crate::Context<Self>) -> impl IntoElement {
                let mut container = image_cache(self.cache.clone())
                    .size_full()
                    .flex()
                    .flex_col();
                for row in 0..1000usize {
                    let path = self.paths[row % self.paths.len()].clone();
                    container = container.child(img(path).size(px(64.)));
                }
                container
            }
        }
        let cache = cx.update(RetainAllImageCache::new);
        let cached_window = cx.add_window({
            let cache = cache.clone();
            let paths = paths.clone();
            move |window, _| {
                window.viewport_size = size(px(1000.), px(700.));
                CachedRows { cache, paths }
            }
        });
        let cached_any: crate::AnyWindowHandle = cached_window.into();
        cx.update_window(cached_any, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(cached_any, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(cx.read(|cx| cache.read(cx).len()), 10);
        for path in &paths {
            let count = PATH_DECODE_COUNTS.lock().get(path).copied().unwrap_or(0);
            assert_eq!(
                count, 2,
                "expected 1 additional decode via RetainAllImageCache"
            );
        }
        cx.update_window(cached_any, |_, window, cx| {
            cache.update(cx, |cache, cx| cache.clear(window, cx));
        })
        .unwrap();
        assert!(cx.read(|cx| cache.read(cx).is_empty()));
    }

    const CRATE_MANIFEST_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");

    fn io_error_kind(result: Result<Vec<u8>, ImageCacheError>) -> io::ErrorKind {
        match result {
            Err(ImageCacheError::Io(error)) => error.kind(),
            other => panic!("expected an IO error, got {other:?}"),
        }
    }

    #[test]
    fn local_image_within_limit_is_read() {
        let path = Path::new(CRATE_MANIFEST_PATH);
        let length = fs::metadata(path).expect("manifest should exist").len();
        let bytes = read_local_image(path, length).expect("file at the limit should be read");
        assert_eq!(bytes.len() as u64, length);
    }

    #[test]
    fn local_image_over_limit_is_rejected() {
        let path = Path::new(CRATE_MANIFEST_PATH);
        let length = fs::metadata(path).expect("manifest should exist").len();
        assert_eq!(
            io_error_kind(read_local_image(path, length - 1)),
            io::ErrorKind::FileTooLarge
        );
    }

    struct UnreadableReader;

    impl io::Read for UnreadableReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("reader should not be read")
        }
    }

    #[test]
    fn local_read_stops_one_byte_past_the_limit() {
        let at_limit = io::Cursor::new(vec![0; 16]);
        let bytes = read_at_most(at_limit, 16, 0).expect("read should succeed");
        assert_eq!(bytes.map(|bytes| bytes.len()), Some(16));

        let over_limit = io::Cursor::new(vec![0; 17]).chain(UnreadableReader);
        let bytes = read_at_most(over_limit, 16, 0).expect("read should succeed");
        assert!(bytes.is_none());
    }

    #[test]
    fn local_image_must_be_a_regular_file() {
        assert_eq!(
            io_error_kind(read_local_image(
                Path::new(env!("CARGO_MANIFEST_DIR")),
                MAX_LOCAL_IMAGE_BYTES
            )),
            io::ErrorKind::InvalidInput
        );

        #[cfg(unix)]
        assert_eq!(
            io_error_kind(read_local_image(
                Path::new("/dev/zero"),
                MAX_LOCAL_IMAGE_BYTES
            )),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(not(target_family = "wasm"))]
    mod remote {
        use super::*;
        use futures::{AsyncRead, executor::block_on};
        use http_client::{FakeHttpClient, RequestTimeout, Response};
        use std::{pin::Pin, task::Poll};

        fn test_uri() -> SharedUri {
            SharedUri::from("https://example.com/image.png")
        }

        fn client_with_response(
            status: u16,
            content_length: Option<u64>,
            body: impl Fn() -> AsyncBody + Send + Sync + 'static,
        ) -> Arc<dyn HttpClient> {
            let body = Arc::new(body);
            FakeHttpClient::create(move |_| {
                let body = body.clone();
                async move {
                    let mut response = Response::builder().status(status);
                    if let Some(content_length) = content_length {
                        response = response.header(CONTENT_LENGTH, content_length);
                    }
                    Ok(response.body(body())?)
                }
            })
        }

        fn assert_too_large(result: Result<Vec<u8>, ImageCacheError>) {
            match result {
                Err(ImageCacheError::Other(error)) => {
                    assert!(error.to_string().contains("exceeds the limit"), "{error}")
                }
                other => panic!("expected a size limit error, got {other:?}"),
            }
        }

        struct UnreadableBody;

        impl AsyncRead for UnreadableBody {
            fn poll_read(
                self: Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
                _: &mut [u8],
            ) -> Poll<io::Result<usize>> {
                panic!("body should not be read")
            }
        }

        fn prefix_then_unreadable(prefix: Vec<u8>) -> AsyncBody {
            AsyncBody::from_reader(futures::AsyncReadExt::chain(
                futures::io::Cursor::new(prefix),
                UnreadableBody,
            ))
        }

        #[test]
        fn reading_stops_one_byte_past_the_limit() {
            let client = client_with_response(200, None, || prefix_then_unreadable(vec![0; 1025]));
            assert_too_large(block_on(fetch_remote_image(client, &test_uri(), 1024)));
        }

        #[test]
        fn body_at_limit_is_accepted() {
            let limit = 16;
            let client = client_with_response(200, None, move || {
                AsyncBody::from_reader(futures::io::Cursor::new(vec![0; limit]))
            });
            let body = block_on(fetch_remote_image(client, &test_uri(), limit as u64))
                .expect("body at the limit should be accepted");
            assert_eq!(body.len(), limit);
        }

        #[test]
        fn oversized_content_length_is_rejected_before_reading() {
            let client =
                client_with_response(200, Some(1025), || AsyncBody::from_reader(UnreadableBody));
            assert_too_large(block_on(fetch_remote_image(client, &test_uri(), 1024)));
        }

        #[test]
        fn failure_status_reports_first_line_of_body() {
            let client = client_with_response(404, None, || {
                AsyncBody::from(b"not found\nmore details".as_slice())
            });
            match block_on(fetch_remote_image(client, &test_uri(), 1024)) {
                Err(ImageCacheError::BadStatus { uri, status, body }) => {
                    assert_eq!(uri, test_uri());
                    assert_eq!(status.as_u16(), 404);
                    assert_eq!(body, "not found");
                }
                other => panic!("expected a bad status error, got {other:?}"),
            }

            let client = client_with_response(500, None, || {
                prefix_then_unreadable(vec![b'a'; MAX_ERROR_BODY_BYTES as usize])
            });
            match block_on(fetch_remote_image(client, &test_uri(), 1024)) {
                Err(ImageCacheError::BadStatus { status, body, .. }) => {
                    assert_eq!(status.as_u16(), 500);
                    assert_eq!(body.len() as u64, MAX_ERROR_BODY_BYTES);
                }
                other => panic!("expected a bad status error, got {other:?}"),
            }
        }

        #[test]
        fn remote_image_request_has_timeout() {
            let timeout = Arc::new(std::sync::Mutex::new(None));
            let client = FakeHttpClient::create({
                let timeout = timeout.clone();
                move |request| {
                    *timeout.lock().unwrap() =
                        request.extensions().get::<RequestTimeout>().cloned();
                    async {
                        Ok(Response::builder()
                            .status(200)
                            .body(AsyncBody::from(vec![0]))?)
                    }
                }
            });
            block_on(fetch_remote_image(client, &test_uri(), 1024)).unwrap();
            assert_eq!(
                *timeout.lock().unwrap(),
                Some(RequestTimeout(REMOTE_IMAGE_TIMEOUT))
            );
        }

        #[gpui::test]
        fn asset_loader_rejects_oversized_remote_content_length(cx: &mut TestAppContext) {
            let client = client_with_response(200, Some(MAX_REMOTE_IMAGE_BYTES + 1), || {
                AsyncBody::from_reader(UnreadableBody)
            });
            let result = cx.update(|cx| {
                cx.set_http_client(client);
                block_on(ImageAssetLoader::load(Resource::Uri(test_uri()), cx))
            });
            match result {
                Err(ImageCacheError::Other(error)) => {
                    assert!(error.to_string().contains("exceeds the limit"), "{error}")
                }
                other => panic!("expected a size limit error, got {other:?}"),
            }
        }
    }
}
