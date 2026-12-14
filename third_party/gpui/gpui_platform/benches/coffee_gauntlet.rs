use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::hint::black_box;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

use gpui::{
    AppContext, Context, DevicePixels, Font, FontFeatures, FontStyle, FontWeight, ImageSource,
    IntoElement, Pixels, PlatformAtlas, PlatformHeadlessRenderer, Point, Render, RenderImage,
    Scene, ScrollDelta, ScrollEvent, SharedString, Size, TextRun, TouchPhase,
    UniformListScrollHandle, VisualTestAppContext, Window, WindowHandle, div, hsla, img,
    prelude::*, px, size, uniform_list,
};

struct GauntletAllocator;

static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);
static TOTAL_ALLOCS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static LOCAL_ALLOCS: Cell<u64> = const { Cell::new(0) };
    static LOCAL_BYTES: Cell<u64> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for GauntletAllocator {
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
static ALLOCATOR: GauntletAllocator = GauntletAllocator;

#[derive(Clone, Copy)]
struct Snap {
    allocs: u64,
    bytes: u64,
}

fn snap() -> Snap {
    Snap {
        allocs: LOCAL_ALLOCS.with(Cell::get),
        bytes: LOCAL_BYTES.with(Cell::get),
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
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

fn make_cx_with_renderer() -> (VisualTestAppContext, RendererSlot) {
    let slot: RendererSlot = Rc::new(RefCell::new(None));
    let factory_slot = slot.clone();
    let platform = gpui::bench_platform(
        Some(Box::new(move || {
            let renderer = gpui_platform::current_headless_renderer()?;
            match renderer {
                Some(inner) => {
                    let shared = Rc::new(RefCell::new(inner));
                    *factory_slot.borrow_mut() = Some(shared.clone());
                    Ok(Some(Box::new(SharedHeadlessRenderer(shared))))
                }
                None => Ok(None),
            }
        })),
        gpui_platform::bench_text_system(),
    );
    (VisualTestAppContext::new(platform), slot)
}

fn make_cx() -> VisualTestAppContext {
    make_cx_with_renderer().0
}

fn scroll_ev(x: f32, y: f32, dy: Pixels) -> gpui::PlatformInput {
    gpui::PlatformInput::Scroll(ScrollEvent {
        position: Point { x: px(x), y: px(y) },
        delta: ScrollDelta::Pixels(Point { x: px(0.0), y: dy }),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    })
}

fn make_thumb(seed: u8, side: u32) -> Arc<RenderImage> {
    let mut buf = vec![0u8; (side * side * 4) as usize];
    for (i, px_bytes) in buf.chunks_exact_mut(4).enumerate() {
        px_bytes[0] = seed.wrapping_add((i & 0xff) as u8);
        px_bytes[1] = seed.wrapping_mul(5).wrapping_add(((i >> 3) & 0xff) as u8);
        px_bytes[2] = 0x60u8.wrapping_add(seed);
        px_bytes[3] = 0xff;
    }
    let rgba = image::RgbaImage::from_raw(side, side, buf).expect("rgba");
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}

struct Shelf7300View {
    labels: Vec<SharedString>,
    thumbs: Vec<Arc<RenderImage>>,
    handle: UniformListScrollHandle,
}

impl Shelf7300View {
    fn new() -> Self {
        let labels = (0..7300)
            .map(|i| SharedString::from(format!("Photo_{i:05}.png · 4.2 MB")))
            .collect();
        let thumbs = (0..32).map(|i| make_thumb(i as u8, 48)).collect();
        Self {
            labels,
            thumbs,
            handle: UniformListScrollHandle::new(),
        }
    }
}

impl Render for Shelf7300View {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.labels.len();
        div().size_full().bg(hsla(0.62, 0.12, 0.11, 1.0)).child(
            uniform_list(
                "shelf-7300",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, _cx| {
                    range
                        .map(|ix| {
                            let thumb = this.thumbs[ix % this.thumbs.len()].clone();
                            div()
                                .id(("shelf", ix))
                                .h(px(40.0))
                                .w_full()
                                .px_2()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded_md()
                                .bg(hsla(0.62, 0.10, 0.16, 1.0))
                                .child(img(ImageSource::Render(thumb)).size(px(28.0)))
                                .child(this.labels[ix].clone())
                        })
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&self.handle),
        )
    }
}

struct List50kView {
    labels: Vec<SharedString>,
    generation: usize,
    handle: UniformListScrollHandle,
}

impl List50kView {
    fn new(count: usize) -> Self {
        let labels = (0..count)
            .map(|i| SharedString::from(format!("Item #{i:05} — system file entry")))
            .collect();
        Self {
            labels,
            generation: 0,
            handle: UniformListScrollHandle::new(),
        }
    }
}

impl Render for List50kView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.labels.len();
        let gen_flag = self.generation & 1;
        div().size_full().bg(hsla(0.6, 0.1, 0.1, 1.0)).child(
            uniform_list(
                "list-50k",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, _cx| {
                    range
                        .map(|ix| {
                            div()
                                .id(("r50k", ix))
                                .h(px(28.0))
                                .w_full()
                                .px_2()
                                .flex()
                                .flex_row()
                                .items_center()
                                .bg(if (ix + gen_flag) % 2 == 0 {
                                    hsla(0.6, 0.1, 0.15, 1.0)
                                } else {
                                    hsla(0.6, 0.1, 0.13, 1.0)
                                })
                                .child(this.labels[ix].clone())
                        })
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&self.handle),
        )
    }
}

struct ChurnListView {
    items: Vec<(u64, SharedString)>,
    next_id: u64,
    handle: UniformListScrollHandle,
}

impl ChurnListView {
    fn new(count: usize) -> Self {
        let items = (0..count as u64)
            .map(|id| (id, SharedString::from(format!("Row id={id:05}"))))
            .collect();
        Self {
            items,
            next_id: count as u64,
            handle: UniformListScrollHandle::new(),
        }
    }

    fn churn(&mut self) {
        if self.items.len() > 10 {
            self.items.remove(3);
            let id = self.next_id;
            self.next_id += 1;
            self.items
                .insert(1, (id, SharedString::from(format!("New id={id:05}"))));
        }
    }
}

impl Render for ChurnListView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.items.len();
        div().size_full().bg(hsla(0.6, 0.1, 0.1, 1.0)).child(
            uniform_list(
                "churn-list",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, _cx| {
                    range
                        .map(|ix| {
                            let (id, ref label) = this.items[ix];
                            div()
                                .id(("churn", id as usize))
                                .h(px(30.0))
                                .w_full()
                                .px_2()
                                .flex()
                                .flex_row()
                                .items_center()
                                .bg(hsla(0.6, 0.1, 0.16, 1.0))
                                .child(label.clone())
                        })
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&self.handle),
        )
    }
}

struct Grid13kView {
    cols: usize,
    rows: usize,
    cells: Vec<SharedString>,
    tick: usize,
    handle: UniformListScrollHandle,
}

impl Grid13kView {
    fn new(rows: usize, cols: usize) -> Self {
        let cells = (0..cols)
            .map(|c| SharedString::from(format!("C{c:02}")))
            .collect();
        Self {
            cols,
            rows,
            cells,
            tick: 0,
            handle: UniformListScrollHandle::new(),
        }
    }
}

impl Render for Grid13kView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows;
        let cols = self.cols;
        let tick = self.tick;
        div().size_full().bg(hsla(0.6, 0.1, 0.1, 1.0)).child(
            uniform_list(
                "grid-13k",
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, _cx| {
                    range
                        .map(|r| {
                            div()
                                .id(("gr", r))
                                .h(px(22.0))
                                .w_full()
                                .flex()
                                .flex_row()
                                .children((0..cols).map(|c| {
                                    div()
                                        .w(px(54.0))
                                        .h(px(20.0))
                                        .bg(hsla(
                                            ((r + c + tick) % 16) as f32 / 16.0,
                                            0.3,
                                            0.2,
                                            1.0,
                                        ))
                                        .child(this.cells[c].clone())
                                }))
                        })
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&self.handle),
        )
    }
}

struct MultiParagraphEditorView {
    paragraphs: Vec<SharedString>,
    active: usize,
    tick: usize,
}

impl MultiParagraphEditorView {
    fn new(count: usize) -> Self {
        let paragraphs = (0..count)
            .map(|i| {
                SharedString::from(format!(
                    "Paragraph {i:02}: The quick brown fox jumps over the lazy dog while GPUI renders crisp typography across multiple wrapped lines at 120Hz."
                ))
            })
            .collect();
        Self {
            paragraphs,
            active: count / 2,
            tick: 0,
        }
    }

    fn type_char(&mut self) {
        self.tick += 1;
        let ch = (b'a' + (self.tick % 26) as u8) as char;
        let mut s = self.paragraphs[self.active].to_string();
        if s.len() > 220 {
            s.truncate(140);
        }
        s.push(ch);
        self.paragraphs[self.active] = SharedString::from(s);
    }
}

impl Render for MultiParagraphEditorView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(hsla(0.6, 0.1, 0.1, 1.0))
            .children(
                self.paragraphs
                    .iter()
                    .enumerate()
                    .map(|(i, text)| div().id(("para", i)).w_full().text_sm().child(text.clone())),
            )
    }
}

fn bench_shelf_7300_scroll() {
    let (mut cx, renderer_slot) = make_cx_with_renderer();
    let window: WindowHandle<Shelf7300View> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| Shelf7300View::new())
        })
        .expect("shelf");
    let headless = renderer_slot.borrow().clone();
    let dev = Size {
        width: DevicePixels(1800),
        height: DevicePixels(1440),
    };
    cx.update_window(window.into(), |_, w, cx| {
        w.draw(cx).clear(cx);
        if let Some(renderer) = &headless {
            let _ = renderer.borrow_mut().render_scene(w.rendered_scene(), dev);
        }
    })
    .expect("w1");
    for _ in 0..8 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(scroll_ev(450.0, 360.0, px(-28.0)), cx);
            w.draw(cx).clear(cx);
        });
    }
    let frames = 120usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    let mut metal_us = Vec::with_capacity(frames);
    let mut metal_allocs = Vec::with_capacity(frames);
    for i in 0..frames {
        let dy = if i < frames / 2 { px(-28.0) } else { px(28.0) };
        let a0 = snap();
        let t0 = Instant::now();
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.dispatch_event(scroll_ev(450.0, 360.0, dy), cx);
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        let m0 = snap();
        let mt0 = Instant::now();
        let _ = cx.update_window(window.into(), |_, w, _cx| {
            if let Some(renderer) = &headless {
                let _ = renderer.borrow_mut().render_scene(w.rendered_scene(), dev);
            }
        });
        let mdt = mt0.elapsed().as_secs_f64() * 1e6;
        let m1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
        metal_us.push(mdt);
        metal_allocs.push((m1.allocs - m0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    metal_us.sort_by(f64::total_cmp);
    metal_allocs.sort_by(f64::total_cmp);
    let live_mb = LIVE_BYTES.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0);
    println!(
        "GAUNTLET shelf_7300_scroll p50_us={:.2} p99_us={:.2} allocs_p50={:.0} metal_p50_us={:.2} metal_allocs_p50={:.0} live_mb={:.2}",
        pct(&us, 0.50),
        pct(&us, 0.99),
        pct(&allocs, 0.50),
        pct(&metal_us, 0.50),
        pct(&metal_allocs, 0.50),
        live_mb
    );
}

fn bench_static_repaint() {
    let mut cx = make_cx();
    let window: WindowHandle<Shelf7300View> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| Shelf7300View::new())
        })
        .expect("static");
    for _ in 0..5 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 100usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    let mut kb = Vec::with_capacity(frames);
    for _ in 0..frames {
        let a0 = snap();
        let t0 = Instant::now();
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
        kb.push((a1.bytes - a0.bytes) as f64 / 1024.0);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    kb.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET static_repaint p50_us={:.2} p95_us={:.2} allocs_p50={:.0} kb_p50={:.2}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50),
        pct(&kb, 0.50)
    );
}

fn bench_50k_virt_rebuild() {
    let mut cx = make_cx();
    let window: WindowHandle<List50kView> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| List50kView::new(50_000))
        })
        .expect("50k");
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 60usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    for _ in 0..frames {
        let a0 = snap();
        let t0 = Instant::now();
        let _ = window.update(&mut cx, |v, _, cx| {
            v.generation += 1;
            cx.notify();
        });
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET rebuild_50k_virt p50_us={:.2} p95_us={:.2} allocs_p50={:.0}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50)
    );
}

fn bench_dynamic_list_churn() {
    let mut cx = make_cx();
    let window: WindowHandle<ChurnListView> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| ChurnListView::new(10_000))
        })
        .expect("churn");
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 60usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    for _ in 0..frames {
        let a0 = snap();
        let t0 = Instant::now();
        let _ = window.update(&mut cx, |v, _, cx| {
            v.churn();
            cx.notify();
        });
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET dynamic_list_churn p50_us={:.2} p95_us={:.2} allocs_p50={:.0}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50)
    );
}

fn bench_grid_13k() {
    let mut cx = make_cx();
    let window: WindowHandle<Grid13kView> = cx
        .open_offscreen_window(size(px(1200.0), px(720.0)), |_w, cx| {
            cx.new(|_| Grid13kView::new(650, 20))
        })
        .expect("grid");
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 40usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    for _ in 0..frames {
        let a0 = snap();
        let t0 = Instant::now();
        let _ = window.update(&mut cx, |v, _, cx| {
            v.tick += 1;
            cx.notify();
        });
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET grid_13k_virt p50_us={:.2} p95_us={:.2} allocs_p50={:.0}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50)
    );
}

fn bench_10k_live_resize() {
    let mut cx = make_cx();
    let window: WindowHandle<List50kView> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| List50kView::new(10_000))
        })
        .expect("resize");
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 60usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    for i in 0..frames {
        let h = 640.0 + ((i % 20) as f32) * 8.0;
        let w_px = 860.0 + ((i % 10) as f32) * 6.0;
        let a0 = snap();
        let t0 = Instant::now();
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.resize(size(px(w_px), px(h)));
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET resize_10k_virt p50_us={:.2} p95_us={:.2} allocs_p50={:.0}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50)
    );
}

fn bench_live_editor_typing() {
    let mut cx = make_cx();
    let window: WindowHandle<MultiParagraphEditorView> = cx
        .open_offscreen_window(size(px(760.0), px(720.0)), |_w, cx| {
            cx.new(|_| MultiParagraphEditorView::new(16))
        })
        .expect("editor");
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
    }
    let frames = 60usize;
    let mut us = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    for _ in 0..frames {
        let a0 = snap();
        let t0 = Instant::now();
        let _ = window.update(&mut cx, |v, _, cx| {
            v.type_char();
            cx.notify();
        });
        let _ = cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
        });
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let a1 = snap();
        us.push(dt);
        allocs.push((a1.allocs - a0.allocs) as f64);
    }
    us.sort_by(f64::total_cmp);
    allocs.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET live_editor_typing p50_us={:.2} p95_us={:.2} allocs_p50={:.0}",
        pct(&us, 0.50),
        pct(&us, 0.95),
        pct(&allocs, 0.50)
    );
}

fn bench_text_and_hittest_micro() {
    let mut cx = make_cx();
    let window: WindowHandle<Grid13kView> = cx
        .open_offscreen_window(size(px(1200.0), px(720.0)), |_w, cx| {
            cx.new(|_| Grid13kView::new(40, 20))
        })
        .expect("hit");
    let _ = cx.update_window(window.into(), |_, w, cx| {
        w.draw(cx).clear(cx);
    });

    let hit_iters = 50_000u64;
    let hit_ns = cx
        .update_window(window.into(), |_, w, _cx| {
            let pt = Point {
                x: px(420.0),
                y: px(310.0),
            };
            let t0 = Instant::now();
            for i in 0..hit_iters {
                let p = Point {
                    x: pt.x + px((i & 7) as f32),
                    y: pt.y + px(((i >> 3) & 7) as f32),
                };
                black_box(w.hit_test_point(p));
            }
            t0.elapsed().as_nanos() as f64 / hit_iters as f64
        })
        .expect("hit bench");

    let font = Font {
        family: SharedString::from(".SystemUIFont"),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let sample = SharedString::from("Tab Row #0042 — ardia.dev/docs/performance");
    let run = TextRun {
        len: sample.len(),
        font: font.clone(),
        color: hsla(0.0, 0.0, 0.9, 1.0),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let warm_iters = 50_000u64;
    let warm_ns = cx
        .update_window(window.into(), |_, w, _cx| {
            let ts = w.text_system().clone();
            black_box(ts.shape_line(sample.clone(), px(13.0), std::slice::from_ref(&run), None));
            let t0 = Instant::now();
            for _ in 0..warm_iters {
                black_box(ts.shape_line(
                    sample.clone(),
                    px(13.0),
                    std::slice::from_ref(&run),
                    None,
                ));
            }
            t0.elapsed().as_nanos() as f64 / warm_iters as f64
        })
        .expect("warm shape");

    let cold_para: String = (0..18)
        .map(|i| {
            format!(
                "Sentence {i}: GPUI lays out multi-paragraph rich text with fast word wrapping and glyph positioning across variable-width fonts. "
            )
        })
        .collect();
    let cold_iters = 100usize;
    let mut cold_us = Vec::with_capacity(cold_iters);
    let _ = cx.update_window(window.into(), |_, w, _cx| {
        let ts = w.text_system().clone();
        for i in 0..cold_iters {
            let text = SharedString::from(format!("{i} {cold_para}"));
            let r = TextRun {
                len: text.len(),
                font: font.clone(),
                color: hsla(0.0, 0.0, 0.9, 1.0),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let t0 = Instant::now();
            black_box(
                ts.shape_text(text, px(13.0), &[r], Some(px(460.0)), None)
                    .expect("wrap"),
            );
            cold_us.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    });
    cold_us.sort_by(f64::total_cmp);
    println!(
        "GAUNTLET text_and_hittest point_hit_ns={:.1} warm_shape_ns={:.1} cold_wrap_p50_us={:.2}",
        hit_ns,
        warm_ns,
        pct(&cold_us, 0.50)
    );
}

fn bench_warm_first_frame() {
    let (mut cx, renderer_slot) = make_cx_with_renderer();
    let t0 = Instant::now();
    let window: WindowHandle<Shelf7300View> = cx
        .open_offscreen_window(size(px(900.0), px(720.0)), |_w, cx| {
            cx.new(|_| Shelf7300View::new())
        })
        .expect("warm");
    let headless = renderer_slot.borrow().clone();
    let dev = Size {
        width: DevicePixels(1800),
        height: DevicePixels(1440),
    };
    cx.update_window(window.into(), |_, w, cx| {
        w.draw(cx).clear(cx);
        if let Some(renderer) = &headless {
            let _ = renderer.borrow_mut().render_scene(w.rendered_scene(), dev);
        }
    })
    .expect("first_frame");
    let first_ms = t0.elapsed().as_secs_f64() * 1e3;
    println!("GAUNTLET warm_first_frame ms={:.2}", first_ms);
}

fn main() {
    bench_warm_first_frame();
    bench_shelf_7300_scroll();
    bench_static_repaint();
    bench_50k_virt_rebuild();
    bench_dynamic_list_churn();
    bench_grid_13k();
    bench_10k_live_resize();
    bench_live_editor_typing();
    bench_text_and_hittest_micro();
}
