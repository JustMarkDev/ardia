use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, DevicePixels, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId,
    KeyBinding, Keystroke, LayoutId, LayoutStats, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, PlatformAtlas, PlatformHeadlessRenderer,
    PlatformInput, Point, Render, Scene, ScrollDelta, ScrollEvent, ScrollSource, ShapedLine,
    SharedString, Size, Style, TextAlign, TextRun, TouchPhase, UTF16Selection, UnderlineStyle,
    VisualTestAppContext, Window, WindowHandle, actions, div, fill, hsla, img, point, prelude::*,
    px, relative, rgb, rgba, size, white,
};

struct AwagyAllocator;

static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);
static TOTAL_ALLOCS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static LOCAL_ALLOCS: Cell<u64> = const { Cell::new(0) };
    static LOCAL_BYTES: Cell<u64> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for AwagyAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            TOTAL_ALLOCS.fetch_add(1, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(sz as i64, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_BYTES.try_with(|c| c.set(c.get() + sz));
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            TOTAL_ALLOCS.fetch_add(1, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(sz as i64, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_BYTES.try_with(|c| c.set(c.get() + sz));
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as i64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let new_sz = new_size as u64;
            let delta = new_size as i64 - layout.size() as i64;
            TOTAL_ALLOCS.fetch_add(1, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(delta, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_BYTES.try_with(|c| c.set(c.get() + new_sz));
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: AwagyAllocator = AwagyAllocator;

#[derive(Clone, Copy)]
struct AllocSnap {
    allocs: u64,
    bytes: u64,
}

fn snap() -> AllocSnap {
    AllocSnap {
        allocs: LOCAL_ALLOCS.with(Cell::get),
        bytes: LOCAL_BYTES.with(Cell::get),
    }
}

#[derive(Clone, Copy, Default)]
struct MemorySample {
    rss_mib: f64,
    phys_footprint_mib: f64,
}

#[cfg(target_os = "macos")]
fn query_memory_mib() -> MemorySample {
    #[repr(C)]
    #[derive(Default)]
    struct TaskVmInfoRev1 {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
    }

    const TASK_VM_INFO: i32 = 22;
    const TASK_VM_INFO_REV1_COUNT: u32 =
        (std::mem::size_of::<TaskVmInfoRev1>() / std::mem::size_of::<i32>()) as u32;

    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(
            target_task: u32,
            flavor: i32,
            task_info_out: *mut TaskVmInfoRev1,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let mut info = TaskVmInfoRev1::default();
    let mut count = TASK_VM_INFO_REV1_COUNT;
    let kr = unsafe { task_info(mach_task_self_, TASK_VM_INFO, &mut info, &mut count) };
    if kr != 0 {
        return MemorySample::default();
    }
    const MIB: f64 = 1024.0 * 1024.0;
    MemorySample {
        rss_mib: info.resident_size as f64 / MIB,
        phys_footprint_mib: info.phys_footprint as f64 / MIB,
    }
}

#[cfg(not(target_os = "macos"))]
fn query_memory_mib() -> MemorySample {
    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
            let mut parts = statm.split_whitespace();
            let _size = parts.next();
            if let Some(resident_pages) = parts.next().and_then(|v| v.parse::<u64>().ok()) {
                let page_bytes = 4096.0;
                let rss_mib = (resident_pages as f64 * page_bytes) / (1024.0 * 1024.0);
                return MemorySample {
                    rss_mib,
                    phys_footprint_mib: rss_mib,
                };
            }
        }
    }
    MemorySample::default()
}

type SharedRendererHandle = Rc<RefCell<Box<dyn PlatformHeadlessRenderer>>>;
type RendererSlot = Rc<RefCell<Option<SharedRendererHandle>>>;

struct SharedHeadlessRenderer(SharedRendererHandle);

impl PlatformHeadlessRenderer for SharedHeadlessRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<image::RgbaImage> {
        self.0.borrow_mut().render_scene_to_image(scene, size)
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> anyhow::Result<()> {
        self.0.borrow_mut().render_scene(scene, size)
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.borrow().sprite_atlas()
    }

    fn render_scene_to_float_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> anyhow::Result<image::Rgba32FImage> {
        self.0.borrow_mut().render_scene_to_float_image(scene, size)
    }

    fn set_deep_color(&mut self, deep_color: bool) -> anyhow::Result<()> {
        self.0.borrow_mut().set_deep_color(deep_color)
    }
}

fn make_cx() -> (VisualTestAppContext, RendererSlot) {
    let slot: RendererSlot = Rc::new(RefCell::new(None));
    let factory_slot = slot.clone();
    let platform = gpui::bench_platform(
        Some(Box::new(move || {
            let renderer = gpui_platform::current_headless_renderer()?;
            match renderer {
                Some(inner) => {
                    let shared = Rc::new(RefCell::new(inner));
                    *factory_slot.borrow_mut() = Some(shared.clone());
                    Ok(Some(Box::new(SharedHeadlessRenderer(shared))
                        as Box<dyn PlatformHeadlessRenderer>))
                }
                None => {
                    *factory_slot.borrow_mut() = None;
                    Ok(None)
                }
            }
        })),
        gpui_platform::bench_text_system(),
    );
    (VisualTestAppContext::new(platform), slot)
}

const LOGICAL_WIDTH: f32 = 1000.0;
const LOGICAL_HEIGHT: f32 = 700.0;
const SCROLL_LINES: f32 = 3.0;
const SCROLL_FRAMES: usize = 288;
const SCROLL_HALF_PERIOD: usize = 72;
const DASHBOARD_PHASE_FRAMES: usize = 120;
const AWAGY_IMAGE_DIR: &str = "/Users/barreloflube/ardia-scratch/awagy/repo/assets/images";

fn resolve_dashboard_image_dir() -> PathBuf {
    let repo_dir = PathBuf::from(AWAGY_IMAGE_DIR);
    let all_present = (0..10).all(|i| repo_dir.join(format!("dashboard-{i}.png")).is_file());
    if all_present {
        return repo_dir;
    }
    let fallback_dir = std::env::temp_dir().join("awagy-bench-images");
    std::fs::create_dir_all(&fallback_dir).expect("create fallback image dir");
    for i in 0..10u32 {
        let path = fallback_dir.join(format!("dashboard-{i}.png"));
        if !path.is_file() {
            generate_fallback_png(&path, i);
        }
    }
    fallback_dir
}

fn generate_fallback_png(path: &Path, seed: u32) {
    let side = 64u32;
    let mut img_buf = image::RgbaImage::new(side, side);
    for y in 0..side {
        for x in 0..side {
            let r = ((x * 4 + seed * 29) & 0xff) as u8;
            let g = ((y * 4 + seed * 53) & 0xff) as u8;
            let b = (((x ^ y) * 3 + seed * 89) & 0xff) as u8;
            img_buf.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    img_buf.save(path).expect("save fallback dashboard png");
}

struct ScrollApp {
    row_count: usize,
}

impl Render for ScrollApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("rows")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .font_family("DejaVu Sans")
            .text_size(px(14.0))
            .line_height(px(24.0))
            .text_color(rgb(0x000000))
            .children((1..=self.row_count).map(|number| {
                div()
                    .w(px(960.0))
                    .h(px(48.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .p(px(12.0))
                    .bg(rgb(if number % 2 == 1 { 0xf5f5f5 } else { 0xe6e6e6 }))
                    .child(format!("Item {number}"))
            }))
    }
}

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Quit,
    ]
);

struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl TextInput {
    fn new(initial: String, cx: &mut Context<Self>) -> Self {
        let end = initial.len();
        Self {
            focus_handle: cx.focus_handle(),
            content: initial.into(),
            placeholder: SharedString::default(),
            selected_range: end..end,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
        }
    }

    fn content(&self) -> &SharedString {
        &self.content
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace('\n', " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .as_ref()
            .char_indices()
            .map(|(index, _)| index)
            .take_while(|index| *index < offset)
            .last()
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .as_ref()
            .char_indices()
            .map(|(index, _)| index)
            .find(|index| *index > offset)
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.marked_range.take();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());

        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        if last_layout.text != self.content {
            return None;
        }
        let utf8_index = last_layout.index_for_x(point.x - line_point.x)?;
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), hsla(0., 0., 0., 0.2))
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = line.x_for_index(cursor);
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    gpui::blue(),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    rgba(0x3311ff30),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let Some(line) = prepaint.line.take() else {
            return;
        };
        if line
            .paint(
                bounds.origin,
                window.line_height(),
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .is_err()
        {
            return;
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .h(px(32.))
            .border_1()
            .border_color(rgb(0xaaaaaa))
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .bg(rgb(0xeeeeee))
            .text_color(rgb(0x202124))
            .line_height(px(22.))
            .text_size(px(14.))
            .child(
                div()
                    .h(px(22. + 4. * 2.))
                    .w_full()
                    .p(px(4.))
                    .bg(white())
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, None),
        KeyBinding::new("delete", Delete, None),
        KeyBinding::new("left", Left, None),
        KeyBinding::new("right", Right, None),
        KeyBinding::new("shift-left", SelectLeft, None),
        KeyBinding::new("shift-right", SelectRight, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("ctrl-a", SelectAll, None),
        KeyBinding::new("cmd-v", Paste, None),
        KeyBinding::new("ctrl-v", Paste, None),
        KeyBinding::new("cmd-c", Copy, None),
        KeyBinding::new("ctrl-c", Copy, None),
        KeyBinding::new("cmd-x", Cut, None),
        KeyBinding::new("ctrl-x", Cut, None),
        KeyBinding::new("home", Home, None),
        KeyBinding::new("end", End, None),
    ]);
}

struct DashboardApp {
    notes: Entity<TextInput>,
    refresh_count: usize,
    enabled: bool,
    image_dir: PathBuf,
}

impl DashboardApp {
    fn refresh(&mut self, _: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_count += 1;
        cx.notify();
    }

    fn toggle(&mut self, _: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.enabled = !self.enabled;
        cx.notify();
    }
}

impl Render for DashboardApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0xffffff))
            .flex()
            .flex_col()
            .font_family("DejaVu Sans")
            .text_color(rgb(0x202124))
            .child(
                div()
                    .h(px(70.))
                    .flex_shrink_0()
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .text_size(px(22.))
                    .child("Project dashboard"),
            )
            .child(
                div()
                    .h(px(56.))
                    .flex_shrink_0()
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(32.))
                    .child(div().w(px(360.)).h(px(40.)).child(self.notes.clone()))
                    .child(
                        div()
                            .id("refresh")
                            .w(px(160.))
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(0xe5e7eb))
                            .cursor_pointer()
                            .on_click(cx.listener(Self::refresh))
                            .child("Refresh"),
                    )
                    .child(
                        div()
                            .id("toggle")
                            .ml(px(16.))
                            .w(px(160.))
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(if self.enabled { 0xc8e6c9 } else { 0xe5e7eb }))
                            .cursor_pointer()
                            .on_click(cx.listener(Self::toggle))
                            .child(if self.enabled { "Enabled" } else { "Disabled" }),
                    ),
            )
            .child(
                div()
                    .h(px(54.))
                    .flex_shrink_0()
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .text_color(rgb(0x555555))
                    .child(format!(
                        "Status: {} | Refresh count: {}",
                        if self.enabled { "enabled" } else { "disabled" },
                        self.refresh_count
                    )),
            )
            .child(
                div()
                    .id("project-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(24.))
                    .children((1..=1000).map(|number| {
                        div()
                            .h(px(92.))
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .border_b_1()
                            .border_color(rgb(0xdddddd))
                            .px(px(8.))
                            .child(
                                img(self
                                    .image_dir
                                    .join(format!("dashboard-{}.png", (number - 1) % 10)))
                                .size(px(64.)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(div().text_size(px(16.)).child(format!("Project {number}")))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(rgb(0x666666))
                                            .child(format!(
                                                "Project {number} includes planning notes, recent activity, and team status."
                                            )),
                                    ),
                            )
                    })),
            )
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn max_of(sorted: &[f64]) -> f64 {
    sorted.last().copied().unwrap_or(0.0)
}

fn scroll_wheel_event(x: f32, y: f32, lines_y: f32) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: point(px(x), px(y)),
        delta: ScrollDelta::Lines(point(0.0, lines_y)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::default(),
        source: ScrollSource::Pointer,
        ..Default::default()
    })
}

fn mouse_move_event(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(x), px(y)),
        modifiers: Modifiers::default(),
        pressed_button: None,
    })
}

fn mouse_down_event(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        position: point(px(x), px(y)),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    })
}

fn mouse_up_event(x: f32, y: f32) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        position: point(px(x), px(y)),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
    })
}

fn submit_metal(renderer: &RendererSlot, scene: &Scene, device_size: Size<DevicePixels>) -> f64 {
    let guard = renderer.borrow();
    let Some(handle) = guard.as_ref() else {
        return 0.0;
    };
    let t0 = Instant::now();
    handle
        .borrow_mut()
        .render_scene(scene, device_size)
        .expect("headless metal render_scene");
    t0.elapsed().as_secs_f64() * 1e6
}

fn device_size_for_window(window: &Window) -> Size<DevicePixels> {
    let scale = window.scale_factor();
    assert!(
        (scale - 2.0).abs() < 1e-3,
        "expected scale factor 2.0, got {scale}"
    );
    Size {
        width: DevicePixels((LOGICAL_WIDTH * scale).round() as i32),
        height: DevicePixels((LOGICAL_HEIGHT * scale).round() as i32),
    }
}

#[derive(Clone, Copy)]
struct PhaseBreakdown {
    build_us: f64,
    layout_us: f64,
    prepaint_us: f64,
    paint_us: f64,
    measure_us: f64,
    shape_us: f64,
    lines_shaped: u64,
    views_built: u64,
    views_reused: u64,
    layer_frames_composited: u64,
}

impl PhaseBreakdown {
    fn from_stats(stats: LayoutStats, frames: usize) -> Self {
        let denom = frames.max(1) as f64;
        Self {
            build_us: stats.build_time.as_secs_f64() * 1e6 / denom,
            layout_us: stats.compute_layout_time.as_secs_f64() * 1e6 / denom,
            prepaint_us: stats.prepaint_time.as_secs_f64() * 1e6 / denom,
            paint_us: stats.paint_time.as_secs_f64() * 1e6 / denom,
            measure_us: stats.measure_time.as_secs_f64() * 1e6 / denom,
            shape_us: stats.shape_time.as_secs_f64() * 1e6 / denom,
            lines_shaped: stats.lines_shaped,
            views_built: stats.views_built,
            views_reused: stats.views_reused,
            layer_frames_composited: stats.layer_frames_composited,
        }
    }
}

struct ColdFrameMetrics {
    cpu_us: f64,
    metal_us: f64,
    total_us: f64,
    allocs: u64,
    alloc_bytes: u64,
    breakdown: PhaseBreakdown,
}

struct ScrollScenarioResult {
    name: String,
    row_count: usize,
    frames: usize,
    cold: ColdFrameMetrics,
    cpu_p50_us: f64,
    cpu_p95_us: f64,
    cpu_p99_us: f64,
    cpu_max_us: f64,
    metal_p50_us: f64,
    metal_p95_us: f64,
    metal_max_us: f64,
    allocs_p50: f64,
    alloc_bytes_p50: f64,
    theoretical_fps: f64,
    rss_mib: f64,
    phys_footprint_mib: f64,
    breakdown: PhaseBreakdown,
}

struct DashboardPhaseResult {
    name: &'static str,
    frames: usize,
    cpu_p50_us: f64,
    cpu_p95_us: f64,
    cpu_p99_us: f64,
    cpu_max_us: f64,
    metal_p50_us: f64,
    metal_p95_us: f64,
    metal_max_us: f64,
    allocs_p50: f64,
    alloc_bytes_p50: f64,
    theoretical_fps: f64,
    rss_mib: f64,
    phys_footprint_mib: f64,
    breakdown: PhaseBreakdown,
}

struct DashboardAllPhasesResult {
    frames: usize,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    worst_frame_us: f64,
    cpu_p50_us: f64,
    cpu_p95_us: f64,
    cpu_p99_us: f64,
    cpu_max_us: f64,
    metal_p50_us: f64,
    allocs_p50: f64,
    alloc_bytes_p50: f64,
    mean_rss_mib: f64,
    mean_phys_footprint_mib: f64,
    peak_phys_footprint_mib: f64,
    breakdown: PhaseBreakdown,
}

fn bench_scroll(row_count: usize) -> ScrollScenarioResult {
    let (mut cx, renderer) = make_cx();
    let cold_start: Rc<Cell<Option<(Instant, AllocSnap)>>> = Rc::new(Cell::new(None));
    let cold_start_cb = cold_start.clone();
    let window: WindowHandle<ScrollApp> = cx
        .open_offscreen_window(size(px(LOGICAL_WIDTH), px(LOGICAL_HEIGHT)), move |w, cx| {
            w.reset_layout_stats();
            let view = cx.new(|_| ScrollApp { row_count });
            cold_start_cb.set(Some((Instant::now(), snap())));
            view
        })
        .expect("open scroll window");
    let cold_cpu_end = Instant::now();
    let cold_a1 = snap();
    let (cold_t0, cold_a0) = cold_start.get().expect("cold start captured");
    let cold_cpu_us = (cold_cpu_end - cold_t0).as_secs_f64() * 1e6;

    let (device_size, cold_metal_us, cold_stats) = cx
        .update_window(window.into(), |_, w, _| {
            let dev = device_size_for_window(w);
            let metal_us = submit_metal(&renderer, w.rendered_scene(), dev);
            (dev, metal_us, w.layout_stats())
        })
        .expect("scroll cold frame");
    assert_eq!(cold_stats.frames, 1, "expected 1 cold frame draw");
    let cold = ColdFrameMetrics {
        cpu_us: cold_cpu_us,
        metal_us: cold_metal_us,
        total_us: cold_cpu_us + cold_metal_us,
        allocs: cold_a1.allocs.saturating_sub(cold_a0.allocs),
        alloc_bytes: cold_a1.bytes.saturating_sub(cold_a0.bytes),
        breakdown: PhaseBreakdown::from_stats(cold_stats, 1),
    };

    cx.update_window(window.into(), |_, w, cx| {
        w.dispatch_event(mouse_move_event(499.0, 350.0), cx);
        w.dispatch_event(mouse_move_event(500.0, 350.0), cx);
        w.draw(cx).clear(cx);
        let _ = submit_metal(&renderer, w.rendered_scene(), device_size);
    })
    .expect("scroll pointer center");

    for step in 0..16usize {
        let lines = if step < 8 {
            -SCROLL_LINES
        } else {
            SCROLL_LINES
        };
        cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(scroll_wheel_event(500.0, 350.0, lines), cx);
            w.draw(cx).clear(cx);
            let _ = submit_metal(&renderer, w.rendered_scene(), device_size);
        })
        .expect("scroll warmup");
    }

    cx.update_window(window.into(), |_, w, _| {
        w.reset_layout_stats();
    })
    .expect("scroll reset stats");

    let mut cpu_samples = Vec::with_capacity(SCROLL_FRAMES);
    let mut metal_samples = Vec::with_capacity(SCROLL_FRAMES);
    let mut alloc_samples = Vec::with_capacity(SCROLL_FRAMES);
    let mut byte_samples = Vec::with_capacity(SCROLL_FRAMES);

    for frame in 0..SCROLL_FRAMES {
        let down = (frame / SCROLL_HALF_PERIOD).is_multiple_of(2);
        let lines = if down { -SCROLL_LINES } else { SCROLL_LINES };
        let a0 = snap();
        let t0 = Instant::now();
        let mut cpu_us = 0.0;
        let mut a1 = a0;
        let mut metal_us = 0.0;
        cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(scroll_wheel_event(500.0, 350.0, lines), cx);
            w.draw(cx).clear(cx);
            cpu_us = t0.elapsed().as_secs_f64() * 1e6;
            a1 = snap();
            metal_us = submit_metal(&renderer, w.rendered_scene(), device_size);
        })
        .expect("scroll measured frame");
        cpu_samples.push(cpu_us);
        metal_samples.push(metal_us);
        alloc_samples.push(a1.allocs.saturating_sub(a0.allocs) as f64);
        byte_samples.push(a1.bytes.saturating_sub(a0.bytes) as f64);
    }

    let stats = cx
        .update_window(window.into(), |_, w, _| w.layout_stats())
        .expect("scroll stats");
    assert!(
        stats.frames + stats.layer_frames_composited >= SCROLL_FRAMES as u64,
        "expected at least {SCROLL_FRAMES} scroll draws (frames={}, composited={})",
        stats.frames,
        stats.layer_frames_composited
    );
    let mem = query_memory_mib();

    cpu_samples.sort_by(f64::total_cmp);
    metal_samples.sort_by(f64::total_cmp);
    alloc_samples.sort_by(f64::total_cmp);
    byte_samples.sort_by(f64::total_cmp);

    let cpu_p50_us = pct(&cpu_samples, 0.50);
    let metal_p50_us = pct(&metal_samples, 0.50);
    let theoretical_fps = if cpu_p50_us + metal_p50_us > 0.0 {
        1e6 / (cpu_p50_us + metal_p50_us)
    } else {
        0.0
    };

    ScrollScenarioResult {
        name: format!("awagy_scroll_{row_count}"),
        row_count,
        frames: SCROLL_FRAMES,
        cold,
        cpu_p50_us,
        cpu_p95_us: pct(&cpu_samples, 0.95),
        cpu_p99_us: pct(&cpu_samples, 0.99),
        cpu_max_us: max_of(&cpu_samples),
        metal_p50_us,
        metal_p95_us: pct(&metal_samples, 0.95),
        metal_max_us: max_of(&metal_samples),
        allocs_p50: pct(&alloc_samples, 0.50),
        alloc_bytes_p50: pct(&byte_samples, 0.50),
        theoretical_fps,
        rss_mib: mem.rss_mib,
        phys_footprint_mib: mem.phys_footprint_mib,
        breakdown: PhaseBreakdown::from_stats(stats, SCROLL_FRAMES),
    }
}

struct DashboardHarness {
    cx: VisualTestAppContext,
    renderer: RendererSlot,
    window: WindowHandle<DashboardApp>,
    device_size: Size<DevicePixels>,
}

struct FrameSamples {
    cpu: Vec<f64>,
    metal: Vec<f64>,
    allocs: Vec<f64>,
    bytes: Vec<f64>,
    mem: Option<Vec<MemorySample>>,
}

impl FrameSamples {
    fn new(capacity: usize, track_memory: bool) -> Self {
        Self {
            cpu: Vec::with_capacity(capacity),
            metal: Vec::with_capacity(capacity),
            allocs: Vec::with_capacity(capacity),
            bytes: Vec::with_capacity(capacity),
            mem: track_memory.then(|| Vec::with_capacity(64)),
        }
    }

    fn record(&mut self, cpu_us: f64, metal_us: f64, a0: AllocSnap, a1: AllocSnap, frame: usize) {
        self.cpu.push(cpu_us);
        self.metal.push(metal_us);
        self.allocs.push(a1.allocs.saturating_sub(a0.allocs) as f64);
        self.bytes.push(a1.bytes.saturating_sub(a0.bytes) as f64);
        if let Some(mem) = self.mem.as_mut()
            && frame.is_multiple_of(8)
        {
            mem.push(query_memory_mib());
        }
    }
}

impl DashboardHarness {
    fn setup(image_dir: &Path) -> Self {
        let (mut cx, renderer) = make_cx();
        cx.update(bind_keys);
        let dir = image_dir.to_path_buf();
        let window: WindowHandle<DashboardApp> = cx
            .open_offscreen_window(size(px(LOGICAL_WIDTH), px(LOGICAL_HEIGHT)), |_w, cx| {
                cx.new(|cx| DashboardApp {
                    notes: cx.new(|cx| TextInput::new("Project notes".into(), cx)),
                    refresh_count: 0,
                    enabled: true,
                    image_dir: dir,
                })
            })
            .expect("open dashboard window");

        let device_size = cx
            .update_window(window.into(), |_, w, _| device_size_for_window(w))
            .expect("dashboard device size");

        for _ in 0..4 {
            cx.update_window(window.into(), |_, w, cx| {
                w.draw(cx).clear(cx);
                let _ = submit_metal(&renderer, w.rendered_scene(), device_size);
            })
            .expect("dashboard image load draw");
            cx.run_until_parked();
        }

        let poly_count = cx
            .update_window(window.into(), |_, w, cx| {
                w.draw(cx).clear(cx);
                let _ = submit_metal(&renderer, w.rendered_scene(), device_size);
                w.rendered_scene().polychrome_sprites.len()
            })
            .expect("dashboard sprite check");
        assert!(
            poly_count > 0,
            "dashboard PNG images failed to decode into polychrome sprites"
        );

        Self {
            cx,
            renderer,
            window,
            device_size,
        }
    }

    fn reset_stats(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, w, _| w.reset_layout_stats())
            .expect("reset dashboard stats");
    }

    fn stats(&mut self) -> LayoutStats {
        self.cx
            .update_window(self.window.into(), |_, w, _| w.layout_stats())
            .expect("read dashboard stats")
    }

    fn focus_input(&mut self) {
        let renderer = &self.renderer;
        let device_size = self.device_size;
        self.cx
            .update_window(self.window.into(), |_, w, cx| {
                w.dispatch_event(mouse_move_event(200.0, 90.0), cx);
                w.dispatch_event(mouse_down_event(200.0, 90.0), cx);
                w.dispatch_event(mouse_up_event(200.0, 90.0), cx);
                w.draw(cx).clear(cx);
                let _ = submit_metal(renderer, w.rendered_scene(), device_size);
            })
            .expect("focus text input");

        let focused = self
            .window
            .update(&mut self.cx, |app, w, cx| {
                app.notes.read(cx).focus_handle(cx).is_focused(w)
            })
            .expect("check text input focus");
        assert!(focused, "clicking (200, 90) did not focus TextInput");
    }

    fn run_typing(&mut self, frames: usize, out: &mut FrameSamples) {
        let initial_content = self
            .window
            .update(&mut self.cx, |app, _, cx| {
                app.notes.read(cx).content().clone()
            })
            .expect("initial text content");
        let renderer = &self.renderer;
        let device_size = self.device_size;

        for frame in 0..frames {
            let ks = typing_keystroke(frame);
            let a0 = snap();
            let t0 = Instant::now();
            let mut cpu_us = 0.0;
            let mut a1 = a0;
            let mut metal_us = 0.0;
            self.cx
                .update_window(self.window.into(), |_, w, cx| {
                    let handled = w.dispatch_keystroke(ks, cx);
                    assert!(handled, "typing keystroke was not handled at frame {frame}");
                    w.draw(cx).clear(cx);
                    cpu_us = t0.elapsed().as_secs_f64() * 1e6;
                    a1 = snap();
                    metal_us = submit_metal(renderer, w.rendered_scene(), device_size);
                })
                .expect("typing frame");
            out.record(cpu_us, metal_us, a0, a1, frame);

            if frame == 0 {
                let after_a = self
                    .window
                    .update(&mut self.cx, |app, _, cx| {
                        app.notes.read(cx).content().clone()
                    })
                    .expect("after a content");
                assert_eq!(
                    after_a.len(),
                    initial_content.len() + 1,
                    "typing 'a' did not append to TextInput"
                );
            }
        }

        let final_content = self
            .window
            .update(&mut self.cx, |app, _, cx| {
                app.notes.read(cx).content().clone()
            })
            .expect("final text content");
        assert_eq!(
            final_content, initial_content,
            "alternating 'a' and backspace should restore initial text"
        );
    }

    fn run_refresh(&mut self, frames: usize, out: &mut FrameSamples) {
        let start_count = self
            .window
            .update(&mut self.cx, |app, _, _| app.refresh_count)
            .expect("refresh start count");

        let renderer = &self.renderer;
        let device_size = self.device_size;
        for frame in 0..frames {
            let a0 = snap();
            let t0 = Instant::now();
            let mut cpu_us = 0.0;
            let mut a1 = a0;
            let mut metal_us = 0.0;
            self.cx
                .update_window(self.window.into(), |_, w, cx| {
                    w.dispatch_event(mouse_move_event(496.0, 90.0), cx);
                    w.dispatch_event(mouse_down_event(496.0, 90.0), cx);
                    w.dispatch_event(mouse_up_event(496.0, 90.0), cx);
                    w.draw(cx).clear(cx);
                    cpu_us = t0.elapsed().as_secs_f64() * 1e6;
                    a1 = snap();
                    metal_us = submit_metal(renderer, w.rendered_scene(), device_size);
                })
                .expect("refresh frame");
            out.record(cpu_us, metal_us, a0, a1, frame);
        }

        let end_count = self
            .window
            .update(&mut self.cx, |app, _, _| app.refresh_count)
            .expect("refresh end count");
        assert_eq!(
            end_count,
            start_count + frames,
            "Refresh button clicks missed target hitbox"
        );
    }

    fn run_toggle(&mut self, frames: usize, out: &mut FrameSamples) {
        let mut prev_enabled = self
            .window
            .update(&mut self.cx, |app, _, _| app.enabled)
            .expect("toggle initial state");

        let renderer = &self.renderer;
        let device_size = self.device_size;
        for frame in 0..frames {
            let a0 = snap();
            let t0 = Instant::now();
            let mut cpu_us = 0.0;
            let mut a1 = a0;
            let mut metal_us = 0.0;
            self.cx
                .update_window(self.window.into(), |_, w, cx| {
                    w.dispatch_event(mouse_move_event(704.0, 90.0), cx);
                    w.dispatch_event(mouse_down_event(704.0, 90.0), cx);
                    w.dispatch_event(mouse_up_event(704.0, 90.0), cx);
                    w.draw(cx).clear(cx);
                    cpu_us = t0.elapsed().as_secs_f64() * 1e6;
                    a1 = snap();
                    metal_us = submit_metal(renderer, w.rendered_scene(), device_size);
                })
                .expect("toggle frame");
            let now_enabled = self
                .window
                .update(&mut self.cx, |app, _, _| app.enabled)
                .expect("toggle state");
            assert_ne!(
                now_enabled, prev_enabled,
                "Toggle button click did not flip enabled at frame {frame}"
            );
            prev_enabled = now_enabled;
            out.record(cpu_us, metal_us, a0, a1, frame);
        }
    }

    fn run_scroll(&mut self, frames: usize, out: &mut FrameSamples) {
        let renderer = &self.renderer;
        let device_size = self.device_size;
        let half = frames / 2;
        for frame in 0..frames {
            let lines = if frame < half {
                -SCROLL_LINES
            } else {
                SCROLL_LINES
            };
            let a0 = snap();
            let t0 = Instant::now();
            let mut cpu_us = 0.0;
            let mut a1 = a0;
            let mut metal_us = 0.0;
            self.cx
                .update_window(self.window.into(), |_, w, cx| {
                    w.dispatch_event(mouse_move_event(500.0, 400.0), cx);
                    w.dispatch_event(scroll_wheel_event(500.0, 400.0, lines), cx);
                    w.draw(cx).clear(cx);
                    cpu_us = t0.elapsed().as_secs_f64() * 1e6;
                    a1 = snap();
                    metal_us = submit_metal(renderer, w.rendered_scene(), device_size);
                })
                .expect("dashboard scroll frame");
            out.record(cpu_us, metal_us, a0, a1, frame);
        }
    }
}

fn typing_keystroke(frame: usize) -> Keystroke {
    if frame.is_multiple_of(2) {
        Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
            shift_consumed: false,
        }
    } else {
        Keystroke::parse("backspace").expect("parse backspace")
    }
}

fn summarize_dashboard_phase(
    name: &'static str,
    frames: usize,
    mut samples: FrameSamples,
    stats: LayoutStats,
) -> DashboardPhaseResult {
    let mem = query_memory_mib();
    samples.cpu.sort_by(f64::total_cmp);
    samples.metal.sort_by(f64::total_cmp);
    samples.allocs.sort_by(f64::total_cmp);
    samples.bytes.sort_by(f64::total_cmp);

    let cpu_p50_us = pct(&samples.cpu, 0.50);
    let metal_p50_us = pct(&samples.metal, 0.50);
    let theoretical_fps = if cpu_p50_us + metal_p50_us > 0.0 {
        1e6 / (cpu_p50_us + metal_p50_us)
    } else {
        0.0
    };

    DashboardPhaseResult {
        name,
        frames,
        cpu_p50_us,
        cpu_p95_us: pct(&samples.cpu, 0.95),
        cpu_p99_us: pct(&samples.cpu, 0.99),
        cpu_max_us: max_of(&samples.cpu),
        metal_p50_us,
        metal_p95_us: pct(&samples.metal, 0.95),
        metal_max_us: max_of(&samples.metal),
        allocs_p50: pct(&samples.allocs, 0.50),
        alloc_bytes_p50: pct(&samples.bytes, 0.50),
        theoretical_fps,
        rss_mib: mem.rss_mib,
        phys_footprint_mib: mem.phys_footprint_mib,
        breakdown: PhaseBreakdown::from_stats(stats, frames),
    }
}

fn bench_dashboard_typing(image_dir: &Path) -> DashboardPhaseResult {
    let mut harness = DashboardHarness::setup(image_dir);
    harness.focus_input();
    let mut warm = FrameSamples::new(8, false);
    harness.run_typing(8, &mut warm);
    harness.reset_stats();

    let mut samples = FrameSamples::new(DASHBOARD_PHASE_FRAMES, false);
    harness.run_typing(DASHBOARD_PHASE_FRAMES, &mut samples);
    let stats = harness.stats();
    assert_eq!(stats.frames, DASHBOARD_PHASE_FRAMES as u64);
    summarize_dashboard_phase(
        "awagy_dashboard_typing",
        DASHBOARD_PHASE_FRAMES,
        samples,
        stats,
    )
}

fn bench_dashboard_refresh(image_dir: &Path) -> DashboardPhaseResult {
    let mut harness = DashboardHarness::setup(image_dir);
    let mut warm = FrameSamples::new(8, false);
    harness.run_refresh(8, &mut warm);
    harness.reset_stats();

    let mut samples = FrameSamples::new(DASHBOARD_PHASE_FRAMES, false);
    harness.run_refresh(DASHBOARD_PHASE_FRAMES, &mut samples);
    let stats = harness.stats();
    assert_eq!(stats.frames, DASHBOARD_PHASE_FRAMES as u64);
    summarize_dashboard_phase(
        "awagy_dashboard_refresh",
        DASHBOARD_PHASE_FRAMES,
        samples,
        stats,
    )
}

fn bench_dashboard_toggle(image_dir: &Path) -> DashboardPhaseResult {
    let mut harness = DashboardHarness::setup(image_dir);
    let mut warm = FrameSamples::new(8, false);
    harness.run_toggle(8, &mut warm);
    harness.reset_stats();

    let mut samples = FrameSamples::new(DASHBOARD_PHASE_FRAMES, false);
    harness.run_toggle(DASHBOARD_PHASE_FRAMES, &mut samples);
    let stats = harness.stats();
    assert_eq!(stats.frames, DASHBOARD_PHASE_FRAMES as u64);
    summarize_dashboard_phase(
        "awagy_dashboard_toggle",
        DASHBOARD_PHASE_FRAMES,
        samples,
        stats,
    )
}

fn bench_dashboard_scroll(image_dir: &Path) -> DashboardPhaseResult {
    let mut harness = DashboardHarness::setup(image_dir);
    let mut warm = FrameSamples::new(16, false);
    harness.run_scroll(16, &mut warm);
    harness.reset_stats();

    let mut samples = FrameSamples::new(DASHBOARD_PHASE_FRAMES, false);
    harness.run_scroll(DASHBOARD_PHASE_FRAMES, &mut samples);
    let stats = harness.stats();
    assert!(
        stats.frames + stats.layer_frames_composited >= DASHBOARD_PHASE_FRAMES as u64,
        "expected at least {DASHBOARD_PHASE_FRAMES} dashboard scroll draws (frames={}, composited={})",
        stats.frames,
        stats.layer_frames_composited
    );
    summarize_dashboard_phase(
        "awagy_dashboard_scroll",
        DASHBOARD_PHASE_FRAMES,
        samples,
        stats,
    )
}

fn bench_dashboard_all_phases(image_dir: &Path) -> DashboardAllPhasesResult {
    let mut harness = DashboardHarness::setup(image_dir);
    harness.focus_input();
    let total_frames = DASHBOARD_PHASE_FRAMES * 4;
    let mut samples = FrameSamples::new(total_frames, true);

    harness.reset_stats();
    if let Some(mem) = samples.mem.as_mut() {
        mem.push(query_memory_mib());
    }
    harness.run_typing(DASHBOARD_PHASE_FRAMES, &mut samples);
    harness.run_refresh(DASHBOARD_PHASE_FRAMES, &mut samples);
    harness.run_toggle(DASHBOARD_PHASE_FRAMES, &mut samples);
    harness.run_scroll(DASHBOARD_PHASE_FRAMES, &mut samples);
    if let Some(mem) = samples.mem.as_mut() {
        mem.push(query_memory_mib());
    }

    let stats = harness.stats();
    assert!(
        stats.frames + stats.layer_frames_composited >= total_frames as u64,
        "unexpected all-phases frame count: frames={} composited={}",
        stats.frames,
        stats.layer_frames_composited
    );

    let mut total_us: Vec<f64> = samples
        .cpu
        .iter()
        .zip(samples.metal.iter())
        .map(|(c, m)| c + m)
        .collect();
    total_us.sort_by(f64::total_cmp);
    samples.cpu.sort_by(f64::total_cmp);
    samples.metal.sort_by(f64::total_cmp);
    samples.allocs.sort_by(f64::total_cmp);
    samples.bytes.sort_by(f64::total_cmp);

    let mem_samples = samples.mem.as_deref().unwrap_or(&[]);
    let mem_n = mem_samples.len().max(1) as f64;
    let mean_rss_mib = mem_samples.iter().map(|s| s.rss_mib).sum::<f64>() / mem_n;
    let mean_phys_footprint_mib = mem_samples
        .iter()
        .map(|s| s.phys_footprint_mib)
        .sum::<f64>()
        / mem_n;
    let peak_phys_footprint_mib = mem_samples
        .iter()
        .map(|s| s.phys_footprint_mib)
        .fold(0.0f64, f64::max);

    DashboardAllPhasesResult {
        frames: total_frames,
        p50_us: pct(&total_us, 0.50),
        p95_us: pct(&total_us, 0.95),
        p99_us: pct(&total_us, 0.99),
        worst_frame_us: max_of(&total_us),
        cpu_p50_us: pct(&samples.cpu, 0.50),
        cpu_p95_us: pct(&samples.cpu, 0.95),
        cpu_p99_us: pct(&samples.cpu, 0.99),
        cpu_max_us: max_of(&samples.cpu),
        metal_p50_us: pct(&samples.metal, 0.50),
        allocs_p50: pct(&samples.allocs, 0.50),
        alloc_bytes_p50: pct(&samples.bytes, 0.50),
        mean_rss_mib,
        mean_phys_footprint_mib,
        peak_phys_footprint_mib,
        breakdown: PhaseBreakdown::from_stats(stats, total_frames),
    }
}

fn breakdown_json(b: &PhaseBreakdown) -> String {
    format!(
        "{{\"build_us\":{:.2},\"layout_us\":{:.2},\"prepaint_us\":{:.2},\"paint_us\":{:.2},\"measure_us\":{:.2},\"shape_us\":{:.2},\"lines_shaped\":{},\"views_built\":{},\"views_reused\":{},\"layer_frames_composited\":{}}}",
        b.build_us,
        b.layout_us,
        b.prepaint_us,
        b.paint_us,
        b.measure_us,
        b.shape_us,
        b.lines_shaped,
        b.views_built,
        b.views_reused,
        b.layer_frames_composited,
    )
}

fn print_human_table(
    scrolls: &[ScrollScenarioResult],
    phases: &[DashboardPhaseResult],
    all_phases: &DashboardAllPhasesResult,
) {
    println!("=== AWAGY Gauntlet (1000x700 @ 2.0x, Metal headless) ===");
    println!(
        "{:<26} {:>9} {:>9} {:>9} {:>9} {:>9} {:>8} {:>10} {:>8} {:>8} {:>8}",
        "scenario",
        "cpu_p50",
        "cpu_p95",
        "cpu_p99",
        "cpu_max",
        "metal_p50",
        "allocs",
        "bytes",
        "fps",
        "rss_mb",
        "phys_mb"
    );
    for s in scrolls {
        println!(
            "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>8.0} {:>10.0} {:>8.1} {:>8.2} {:>8.2}",
            s.name,
            s.cpu_p50_us,
            s.cpu_p95_us,
            s.cpu_p99_us,
            s.cpu_max_us,
            s.metal_p50_us,
            s.allocs_p50,
            s.alloc_bytes_p50,
            s.theoretical_fps,
            s.rss_mib,
            s.phys_footprint_mib
        );
    }
    for p in phases {
        println!(
            "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>8.0} {:>10.0} {:>8.1} {:>8.2} {:>8.2}",
            p.name,
            p.cpu_p50_us,
            p.cpu_p95_us,
            p.cpu_p99_us,
            p.cpu_max_us,
            p.metal_p50_us,
            p.allocs_p50,
            p.alloc_bytes_p50,
            p.theoretical_fps,
            p.rss_mib,
            p.phys_footprint_mib
        );
    }
    println!(
        "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>8.0} {:>10.0} {:>8.1} {:>8.2} {:>8.2} (peak={:.2})",
        "awagy_dashboard_all_phases",
        all_phases.cpu_p50_us,
        all_phases.cpu_p95_us,
        all_phases.cpu_p99_us,
        all_phases.cpu_max_us,
        all_phases.metal_p50_us,
        all_phases.allocs_p50,
        all_phases.alloc_bytes_p50,
        if all_phases.p50_us > 0.0 {
            1e6 / all_phases.p50_us
        } else {
            0.0
        },
        all_phases.mean_rss_mib,
        all_phases.mean_phys_footprint_mib,
        all_phases.peak_phys_footprint_mib
    );
    println!(
        "  all_phases combined (cpu+metal): p50={:.1}us p95={:.1}us p99={:.1}us worst={:.1}us",
        all_phases.p50_us, all_phases.p95_us, all_phases.p99_us, all_phases.worst_frame_us
    );

    println!();
    println!("=== Cold First-Frame (Scroll) ===");
    println!(
        "{:<20} {:>10} {:>10} {:>10} {:>10} {:>12} {:>10} {:>10} {:>10} {:>10}",
        "scenario",
        "cold_cpu",
        "cold_mtl",
        "cold_tot",
        "allocs",
        "bytes",
        "build",
        "layout",
        "prepaint",
        "paint"
    );
    for s in scrolls {
        println!(
            "{:<20} {:>8.1}us {:>8.1}us {:>8.1}us {:>10} {:>12} {:>8.1}us {:>8.1}us {:>8.1}us {:>8.1}us",
            s.name,
            s.cold.cpu_us,
            s.cold.metal_us,
            s.cold.total_us,
            s.cold.allocs,
            s.cold.alloc_bytes,
            s.cold.breakdown.build_us,
            s.cold.breakdown.layout_us,
            s.cold.breakdown.prepaint_us,
            s.cold.breakdown.paint_us
        );
    }

    println!();
    println!("=== Per-Frame Bottleneck Breakdown (mean us/frame) ===");
    println!(
        "{:<26} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>7} {:>7} {:>7}",
        "scenario",
        "build",
        "layout",
        "prepaint",
        "paint",
        "measure",
        "shape",
        "shaped",
        "reused",
        "comp"
    );
    for s in scrolls {
        let b = &s.breakdown;
        println!(
            "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7} {:>7} {:>7}",
            s.name,
            b.build_us,
            b.layout_us,
            b.prepaint_us,
            b.paint_us,
            b.measure_us,
            b.shape_us,
            b.lines_shaped,
            b.views_reused,
            b.layer_frames_composited
        );
    }
    for p in phases {
        let b = &p.breakdown;
        println!(
            "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7} {:>7} {:>7}",
            p.name,
            b.build_us,
            b.layout_us,
            b.prepaint_us,
            b.paint_us,
            b.measure_us,
            b.shape_us,
            b.lines_shaped,
            b.views_reused,
            b.layer_frames_composited
        );
    }
    let b = &all_phases.breakdown;
    println!(
        "{:<26} {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7.1}us {:>7} {:>7} {:>7}",
        "awagy_dashboard_all_phases",
        b.build_us,
        b.layout_us,
        b.prepaint_us,
        b.paint_us,
        b.measure_us,
        b.shape_us,
        b.lines_shaped,
        b.views_reused,
        b.layer_frames_composited
    );
}

fn print_json(
    scrolls: &[ScrollScenarioResult],
    phases: &[DashboardPhaseResult],
    all_phases: &DashboardAllPhasesResult,
    image_dir: &Path,
) {
    let mut entries = Vec::new();
    for s in scrolls {
        entries.push(format!(
            "\"{}\":{{\"rows\":{},\"frames\":{},\"cold\":{{\"cpu_us\":{:.2},\"metal_us\":{:.2},\"total_us\":{:.2},\"allocs\":{},\"alloc_bytes\":{},\"breakdown\":{}}},\"cpu_p50_us\":{:.2},\"cpu_p95_us\":{:.2},\"cpu_p99_us\":{:.2},\"cpu_max_us\":{:.2},\"metal_p50_us\":{:.2},\"metal_p95_us\":{:.2},\"metal_max_us\":{:.2},\"allocs_p50\":{:.0},\"alloc_bytes_p50\":{:.0},\"theoretical_fps\":{:.2},\"rss_mib\":{:.2},\"phys_footprint_mib\":{:.2},\"breakdown\":{}}}",
            s.name,
            s.row_count,
            s.frames,
            s.cold.cpu_us,
            s.cold.metal_us,
            s.cold.total_us,
            s.cold.allocs,
            s.cold.alloc_bytes,
            breakdown_json(&s.cold.breakdown),
            s.cpu_p50_us,
            s.cpu_p95_us,
            s.cpu_p99_us,
            s.cpu_max_us,
            s.metal_p50_us,
            s.metal_p95_us,
            s.metal_max_us,
            s.allocs_p50,
            s.alloc_bytes_p50,
            s.theoretical_fps,
            s.rss_mib,
            s.phys_footprint_mib,
            breakdown_json(&s.breakdown),
        ));
    }
    for p in phases {
        entries.push(format!(
            "\"{}\":{{\"frames\":{},\"cpu_p50_us\":{:.2},\"cpu_p95_us\":{:.2},\"cpu_p99_us\":{:.2},\"cpu_max_us\":{:.2},\"metal_p50_us\":{:.2},\"metal_p95_us\":{:.2},\"metal_max_us\":{:.2},\"allocs_p50\":{:.0},\"alloc_bytes_p50\":{:.0},\"theoretical_fps\":{:.2},\"rss_mib\":{:.2},\"phys_footprint_mib\":{:.2},\"breakdown\":{}}}",
            p.name,
            p.frames,
            p.cpu_p50_us,
            p.cpu_p95_us,
            p.cpu_p99_us,
            p.cpu_max_us,
            p.metal_p50_us,
            p.metal_p95_us,
            p.metal_max_us,
            p.allocs_p50,
            p.alloc_bytes_p50,
            p.theoretical_fps,
            p.rss_mib,
            p.phys_footprint_mib,
            breakdown_json(&p.breakdown),
        ));
    }
    entries.push(format!(
        "\"awagy_dashboard_all_phases\":{{\"frames\":{},\"p50_us\":{:.2},\"p95_us\":{:.2},\"p99_us\":{:.2},\"worst_frame_us\":{:.2},\"cpu_p50_us\":{:.2},\"cpu_p95_us\":{:.2},\"cpu_p99_us\":{:.2},\"cpu_max_us\":{:.2},\"metal_p50_us\":{:.2},\"allocs_p50\":{:.0},\"alloc_bytes_p50\":{:.0},\"mean_rss_mib\":{:.2},\"mean_phys_footprint_mib\":{:.2},\"peak_phys_footprint_mib\":{:.2},\"breakdown\":{}}}",
        all_phases.frames,
        all_phases.p50_us,
        all_phases.p95_us,
        all_phases.p99_us,
        all_phases.worst_frame_us,
        all_phases.cpu_p50_us,
        all_phases.cpu_p95_us,
        all_phases.cpu_p99_us,
        all_phases.cpu_max_us,
        all_phases.metal_p50_us,
        all_phases.allocs_p50,
        all_phases.alloc_bytes_p50,
        all_phases.mean_rss_mib,
        all_phases.mean_phys_footprint_mib,
        all_phases.peak_phys_footprint_mib,
        breakdown_json(&all_phases.breakdown),
    ));

    let escaped_dir = image_dir
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    println!();
    println!("AWAGY_JSON_BEGIN");
    println!(
        "{{\"window\":{{\"logical_width\":{},\"logical_height\":{},\"scale_factor\":2.0}},\"image_dir\":\"{}\",\"scenarios\":{{{}}}}}",
        LOGICAL_WIDTH as u32,
        LOGICAL_HEIGHT as u32,
        escaped_dir,
        entries.join(",")
    );
    println!("AWAGY_JSON_END");
}

fn main() {
    let image_dir = resolve_dashboard_image_dir();
    let scrolls = [1000usize, 3000, 5000, 7000]
        .into_iter()
        .map(bench_scroll)
        .collect::<Vec<_>>();
    let phases = vec![
        bench_dashboard_typing(&image_dir),
        bench_dashboard_refresh(&image_dir),
        bench_dashboard_toggle(&image_dir),
        bench_dashboard_scroll(&image_dir),
    ];
    let all_phases = bench_dashboard_all_phases(&image_dir);
    print_human_table(&scrolls, &phases, &all_phases);
    print_json(&scrolls, &phases, &all_phases, &image_dir);
}
