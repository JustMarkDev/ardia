use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

use gpui::{
    AppContext, Context, DevicePixels, Entity, Font, FontFeatures, FontStyle, FontWeight,
    ImageSource, IntoElement, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent,
    ScrollHandle, SharedString, Size, TouchPhase, UniformListScrollHandle, VisualTestAppContext,
    Window, WindowHandle, div, hsla, img, prelude::*, px, size, uniform_list,
};

struct TurboAllocator;

static TOTAL_ALLOCS: AtomicU64 = AtomicU64::new(0);
static TOTAL_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);

thread_local! {
    static LOCAL_ALLOCS: Cell<u64> = const { Cell::new(0) };
    static LOCAL_ALLOC_BYTES: Cell<u64> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for TurboAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            TOTAL_ALLOCS.fetch_add(1, Ordering::Relaxed);
            TOTAL_ALLOC_BYTES.fetch_add(sz, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(sz as i64, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_ALLOC_BYTES.try_with(|c| c.set(c.get() + sz));
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            TOTAL_ALLOCS.fetch_add(1, Ordering::Relaxed);
            TOTAL_ALLOC_BYTES.fetch_add(sz, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(sz as i64, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_ALLOC_BYTES.try_with(|c| c.set(c.get() + sz));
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
            TOTAL_ALLOC_BYTES.fetch_add(new_sz, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(delta, Ordering::Relaxed);
            let _ = LOCAL_ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = LOCAL_ALLOC_BYTES.try_with(|c| c.set(c.get() + new_sz));
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: TurboAllocator = TurboAllocator;

#[derive(Clone, Copy)]
struct AllocSnap {
    local_allocs: u64,
    local_bytes: u64,
    live_bytes: i64,
}

fn snap_allocs() -> AllocSnap {
    AllocSnap {
        local_allocs: LOCAL_ALLOCS.with(Cell::get),
        local_bytes: LOCAL_ALLOC_BYTES.with(Cell::get),
        live_bytes: LIVE_BYTES.load(Ordering::Relaxed),
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn make_context() -> VisualTestAppContext {
    let platform = gpui::bench_platform(
        Some(Box::new(gpui_platform::current_headless_renderer)),
        gpui_platform::bench_text_system(),
    );
    VisualTestAppContext::new(platform)
}

fn scroll_event(x: f32, y: f32, dy: Pixels) -> gpui::PlatformInput {
    gpui::PlatformInput::Scroll(ScrollEvent {
        position: Point { x: px(x), y: px(y) },
        delta: ScrollDelta::Pixels(Point { x: px(0.0), y: dy }),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    })
}

struct UniformListBenchView {
    rows: Vec<SharedString>,
    subtitles: Vec<SharedString>,
    scroll_handle: UniformListScrollHandle,
}

impl UniformListBenchView {
    fn new(count: usize) -> Self {
        let rows = (0..count)
            .map(|i| SharedString::from(format!("Tab Row #{i:04} — ardia.dev/docs/performance")))
            .collect();
        let subtitles = (0..count)
            .map(|i| SharedString::from(format!("workspace-{} · 120fps", i % 8)))
            .collect();
        Self {
            rows,
            subtitles,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }
}

impl Render for UniformListBenchView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.rows.len();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla(0.62, 0.14, 0.10, 1.0))
            .p_2()
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(hsla(0.62, 0.12, 0.14, 1.0))
                    .child(
                        uniform_list(
                            "turbo-uniform-list",
                            count,
                            cx.processor(|this, range: std::ops::Range<usize>, _window, _cx| {
                                range
                                    .map(|ix| {
                                        div()
                                            .id(("row", ix))
                                            .h(px(34.0))
                                            .w_full()
                                            .px_2()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .rounded_md()
                                            .bg(if ix % 2 == 0 {
                                                hsla(0.62, 0.10, 0.17, 1.0)
                                            } else {
                                                hsla(0.62, 0.10, 0.15, 1.0)
                                            })
                                            .hover(|s| s.bg(hsla(0.62, 0.25, 0.25, 1.0)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(div().size(px(14.0)).rounded_sm().bg(
                                                        hsla(
                                                            (ix % 12) as f32 / 12.0,
                                                            0.65,
                                                            0.55,
                                                            1.0,
                                                        ),
                                                    ))
                                                    .child(this.rows[ix].clone()),
                                            )
                                            .child(this.subtitles[ix].clone())
                                    })
                                    .collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.scroll_handle),
                    ),
            )
    }
}

struct ScrollDivBenchView {
    labels: Vec<SharedString>,
    scroll_handle: ScrollHandle,
}

impl ScrollDivBenchView {
    fn new(count: usize) -> Self {
        let labels = (0..count)
            .map(|i| SharedString::from(format!("Card #{i:03} — sidebar item with rounded frame")))
            .collect();
        Self {
            labels,
            scroll_handle: ScrollHandle::new(),
        }
    }
}

impl Render for ScrollDivBenchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla(0.60, 0.12, 0.11, 1.0))
            .p_2()
            .child(
                div()
                    .id("turbo-scroll-div")
                    .flex_1()
                    .w_full()
                    .rounded_lg()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .bg(hsla(0.60, 0.10, 0.15, 1.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .children(self.labels.iter().enumerate().map(|(ix, label)| {
                        div()
                            .id(("card", ix))
                            .h(px(36.0))
                            .w_full()
                            .px_2()
                            .rounded_md()
                            .border_1()
                            .border_color(hsla(0.60, 0.10, 0.28, 1.0))
                            .bg(hsla(0.60, 0.10, 0.19, 1.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(label.clone())
                            .child(div().w(px(28.0)).h(px(16.0)).rounded_sm().bg(hsla(
                                (ix % 9) as f32 / 9.0,
                                0.55,
                                0.45,
                                1.0,
                            )))
                    })),
            )
    }
}

struct Panel {
    title: SharedString,
    cells: Vec<SharedString>,
    tick: usize,
}

impl Panel {
    fn new(index: usize, count: usize) -> Self {
        let cells = (0..count)
            .map(|c| SharedString::from(format!("{}", (c + index) % 97)))
            .collect();
        Self {
            title: SharedString::from(format!("panel {index}")),
            cells,
            tick: index,
        }
    }
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let tick = self.tick;
        div()
            .flex()
            .flex_col()
            .w(px(220.0))
            .p_1()
            .rounded_md()
            .bg(hsla(0.6, 0.2, 0.18, 1.0))
            .child(self.title.clone())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .children(self.cells.iter().enumerate().map(|(i, label)| {
                        div()
                            .w(px(26.0))
                            .h(px(14.0))
                            .bg(hsla(((i + tick) % 16) as f32 / 16.0, 0.35, 0.25, 1.0))
                            .hover(|style| style.bg(hsla(0.1, 0.6, 0.4, 1.0)))
                            .child(label.clone())
                    })),
            )
    }
}

struct Dashboard {
    panels: Vec<Entity<Panel>>,
}

impl Render for Dashboard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .children(self.panels.iter().cloned())
    }
}

struct ImageGalleryView {
    images: Vec<Arc<RenderImage>>,
    visible: bool,
}

impl Render for ImageGalleryView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().size_full().bg(hsla(0.0, 0.0, 0.1, 1.0));
        }
        div()
            .size_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_1()
            .children(
                self.images
                    .iter()
                    .map(|image| img(ImageSource::Render(image.clone())).size(px(64.0))),
            )
    }
}

fn make_render_image(seed: u8, side: u32) -> Arc<RenderImage> {
    let mut buf = vec![0u8; (side * side * 4) as usize];
    for (idx, px_bytes) in buf.chunks_exact_mut(4).enumerate() {
        px_bytes[0] = seed.wrapping_add((idx & 0xff) as u8);
        px_bytes[1] = seed.wrapping_mul(3).wrapping_add(((idx >> 4) & 0xff) as u8);
        px_bytes[2] = 0x80u8.wrapping_add(seed);
        px_bytes[3] = 0xff;
    }
    let rgba = image::RgbaImage::from_raw(side, side, buf).expect("rgba");
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}

fn bench_scroll_uniform_list() {
    let mut cx = make_context();
    let window: WindowHandle<UniformListBenchView> = cx
        .open_offscreen_window(size(px(480.0), px(720.0)), |_window, cx| {
            cx.new(|_| UniformListBenchView::new(1000))
        })
        .expect("open uniform_list window");
    let mut headless = gpui_platform::current_headless_renderer().ok().flatten();
    let device_size = Size {
        width: DevicePixels(960),
        height: DevicePixels(1440),
    };

    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        if let Some(renderer) = headless.as_mut() {
            renderer
                .render_scene(window.rendered_scene(), device_size)
                .expect("render");
        }
    })
    .expect("warmup 1");
    for _ in 0..10 {
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(scroll_event(240.0, 360.0, px(-24.0)), cx);
            window.draw(cx).clear(cx);
        });
    }

    let frames = 120usize;
    let mut draw_us = Vec::with_capacity(frames);
    let mut gpu_us = Vec::with_capacity(frames);
    let mut frame_allocs = Vec::with_capacity(frames);
    let mut frame_bytes = Vec::with_capacity(frames);
    let mut gpu_allocs = Vec::with_capacity(frames);
    let _ = cx.update_window(window.into(), |_, window, _| {
        window.reset_layout_stats();
    });

    for step in 0..frames {
        let dy: Pixels = if step < frames / 2 {
            px(-28.0)
        } else {
            px(28.0)
        };
        let a0 = snap_allocs();
        let t0 = Instant::now();
        let mut t1 = t0;
        let mut a1 = a0;
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(scroll_event(240.0, 360.0, dy), cx);
            window.draw(cx).clear(cx);
            t1 = Instant::now();
            a1 = snap_allocs();
            if step % 4 == 0
                && let Some(renderer) = headless.as_mut()
            {
                let _ = renderer.render_scene(window.rendered_scene(), device_size);
            }
        });
        let t2 = Instant::now();
        let a2 = snap_allocs();
        draw_us.push((t1 - t0).as_secs_f64() * 1e6);
        frame_allocs.push((a1.local_allocs - a0.local_allocs) as f64);
        frame_bytes.push((a1.local_bytes - a0.local_bytes) as f64);
        if step % 4 == 0 {
            gpu_us.push((t2 - t1).as_secs_f64() * 1e6);
            gpu_allocs.push((a2.local_allocs - a1.local_allocs) as f64);
        }
    }

    let stats = cx
        .update_window(window.into(), |_, window, _| window.layout_stats())
        .expect("stats");
    draw_us.sort_by(f64::total_cmp);
    gpu_us.sort_by(f64::total_cmp);
    frame_allocs.sort_by(f64::total_cmp);
    frame_bytes.sort_by(f64::total_cmp);
    gpu_allocs.sort_by(f64::total_cmp);
    println!(
        "METRIC scroll_uniform_list draw_p50_us={:.1} draw_p95_us={:.1} metal_p50_us={:.1} allocs_p50={:.0} metal_allocs_p50={:.0} alloc_kb_p50={:.1} build_us={:.1} layout_us={:.1} prepaint_us={:.1} paint_us={:.1}",
        percentile(&draw_us, 0.50),
        percentile(&draw_us, 0.95),
        percentile(&gpu_us, 0.50),
        percentile(&frame_allocs, 0.50),
        percentile(&gpu_allocs, 0.50),
        percentile(&frame_bytes, 0.50) / 1024.0,
        stats.build_time.as_secs_f64() * 1e6 / frames as f64,
        stats.compute_layout_time.as_secs_f64() * 1e6 / frames as f64,
        stats.prepaint_time.as_secs_f64() * 1e6 / frames as f64,
        stats.paint_time.as_secs_f64() * 1e6 / frames as f64,
    );
}

fn bench_scroll_div_rounded() {
    let mut cx = make_context();
    let window: WindowHandle<ScrollDivBenchView> = cx
        .open_offscreen_window(size(px(480.0), px(720.0)), |_window, cx| {
            cx.new(|_| ScrollDivBenchView::new(160))
        })
        .expect("open scroll_div window");
    let mut headless = gpui_platform::current_headless_renderer().ok().flatten();
    let device_size = Size {
        width: DevicePixels(960),
        height: DevicePixels(1440),
    };

    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        if let Some(renderer) = headless.as_mut() {
            renderer
                .render_scene(window.rendered_scene(), device_size)
                .expect("render");
        }
    })
    .expect("warmup");
    for _ in 0..12 {
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(scroll_event(240.0, 360.0, px(-18.0)), cx);
            window.draw(cx).clear(cx);
        });
    }

    let frames = 120usize;
    let mut draw_us = Vec::with_capacity(frames);
    let mut gpu_us = Vec::with_capacity(frames);
    let mut frame_allocs = Vec::with_capacity(frames);
    let mut frame_bytes = Vec::with_capacity(frames);
    let mut gpu_allocs = Vec::with_capacity(frames);
    let _ = cx.update_window(window.into(), |_, window, _| {
        window.reset_layout_stats();
    });

    for step in 0..frames {
        let dy: Pixels = if step < frames / 2 {
            px(-18.0)
        } else {
            px(18.0)
        };
        let a0 = snap_allocs();
        let t0 = Instant::now();
        let mut t1 = t0;
        let mut a1 = a0;
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(scroll_event(240.0, 360.0, dy), cx);
            window.draw(cx).clear(cx);
            t1 = Instant::now();
            a1 = snap_allocs();
            if step % 4 == 0
                && let Some(renderer) = headless.as_mut()
            {
                let _ = renderer.render_scene(window.rendered_scene(), device_size);
            }
        });
        let t2 = Instant::now();
        let a2 = snap_allocs();
        draw_us.push((t1 - t0).as_secs_f64() * 1e6);
        frame_allocs.push((a1.local_allocs - a0.local_allocs) as f64);
        frame_bytes.push((a1.local_bytes - a0.local_bytes) as f64);
        if step % 4 == 0 {
            gpu_us.push((t2 - t1).as_secs_f64() * 1e6);
            gpu_allocs.push((a2.local_allocs - a1.local_allocs) as f64);
        }
    }

    let stats = cx
        .update_window(window.into(), |_, window, _| window.layout_stats())
        .expect("stats");
    draw_us.sort_by(f64::total_cmp);
    gpu_us.sort_by(f64::total_cmp);
    frame_allocs.sort_by(f64::total_cmp);
    frame_bytes.sort_by(f64::total_cmp);
    gpu_allocs.sort_by(f64::total_cmp);
    println!(
        "METRIC scroll_div_rounded draw_p50_us={:.1} draw_p95_us={:.1} metal_p50_us={:.1} allocs_p50={:.0} metal_allocs_p50={:.0} alloc_kb_p50={:.1} build_us={:.1} layout_us={:.1} prepaint_us={:.1} paint_us={:.1} composited={}",
        percentile(&draw_us, 0.50),
        percentile(&draw_us, 0.95),
        percentile(&gpu_us, 0.50),
        percentile(&frame_allocs, 0.50),
        percentile(&gpu_allocs, 0.50),
        percentile(&frame_bytes, 0.50) / 1024.0,
        stats.build_time.as_secs_f64() * 1e6 / frames as f64,
        stats.compute_layout_time.as_secs_f64() * 1e6 / frames as f64,
        stats.prepaint_time.as_secs_f64() * 1e6 / frames as f64,
        stats.paint_time.as_secs_f64() * 1e6 / frames as f64,
        stats.layer_frames_composited,
    );
}

fn bench_dashboard_retained(changing: usize, label: &str) {
    let mut cx = make_context();
    let window: WindowHandle<Dashboard> = cx
        .open_offscreen_window(size(px(1400.0), px(900.0)), |_window, cx| {
            let panels = (0..40)
                .map(|index| cx.new(|_| Panel::new(index, 48)))
                .collect();
            cx.new(|_| Dashboard { panels })
        })
        .expect("open dashboard window");
    let panels = window
        .update(&mut cx, |view, _, _| view.panels.clone())
        .expect("panels");
    let mut headless = gpui_platform::current_headless_renderer().ok().flatten();
    let device_size = Size {
        width: DevicePixels(2800),
        height: DevicePixels(1800),
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        if let Some(renderer) = headless.as_mut() {
            renderer
                .render_scene(window.rendered_scene(), device_size)
                .expect("render");
        }
    })
    .expect("warmup");
    let _ = cx.update_window(window.into(), |_, window, _| {
        window.reset_layout_stats();
    });

    let frames = 80usize;
    let mut draw_us = Vec::with_capacity(frames);
    let mut gpu_us = Vec::with_capacity(frames);
    let mut frame_allocs = Vec::with_capacity(frames);
    let mut frame_bytes = Vec::with_capacity(frames);

    for frame in 0..frames {
        let a0 = snap_allocs();
        let t0 = Instant::now();
        let mut t1 = t0;
        let mut a1 = a0;
        cx.update(|cx| {
            for n in 0..changing {
                panels[(frame * 7 + n * 13) % panels.len()].update(cx, |panel, cx| {
                    panel.tick += 1;
                    cx.notify();
                });
            }
        });
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            t1 = Instant::now();
            a1 = snap_allocs();
            if frame % 4 == 0
                && let Some(renderer) = headless.as_mut()
            {
                let _ = renderer.render_scene(window.rendered_scene(), device_size);
            }
        });
        let t2 = Instant::now();
        draw_us.push((t1 - t0).as_secs_f64() * 1e6);
        frame_allocs.push((a1.local_allocs - a0.local_allocs) as f64);
        frame_bytes.push((a1.local_bytes - a0.local_bytes) as f64);
        if frame % 4 == 0 {
            gpu_us.push((t2 - t1).as_secs_f64() * 1e6);
        }
    }

    let stats = cx
        .update_window(window.into(), |_, window, _| window.layout_stats())
        .expect("stats");
    draw_us.sort_by(f64::total_cmp);
    gpu_us.sort_by(f64::total_cmp);
    frame_allocs.sort_by(f64::total_cmp);
    frame_bytes.sort_by(f64::total_cmp);
    println!(
        "METRIC {label} draw_p50_us={:.1} draw_p95_us={:.1} metal_p50_us={:.1} allocs_p50={:.0} alloc_kb_p50={:.1} build_us={:.1} layout_us={:.1} prepaint_us={:.1} paint_us={:.1}",
        percentile(&draw_us, 0.50),
        percentile(&draw_us, 0.95),
        percentile(&gpu_us, 0.50),
        percentile(&frame_allocs, 0.50),
        percentile(&frame_bytes, 0.50) / 1024.0,
        stats.build_time.as_secs_f64() * 1e6 / frames as f64,
        stats.compute_layout_time.as_secs_f64() * 1e6 / frames as f64,
        stats.prepaint_time.as_secs_f64() * 1e6 / frames as f64,
        stats.paint_time.as_secs_f64() * 1e6 / frames as f64,
    );
}

fn bench_startup_metal_and_fonts() {
    #[cfg(target_os = "macos")]
    {
        let a0 = snap_allocs();
        let t0 = Instant::now();
        let _r1 = gpui_macos::metal_renderer::MetalHeadlessRenderer::new().expect("metal 1");
        let cold_ms = t0.elapsed().as_secs_f64() * 1e3;
        let a1 = snap_allocs();

        let t1 = Instant::now();
        let _r2 = gpui_macos::metal_renderer::MetalHeadlessRenderer::new().expect("metal 2");
        let second_ms = t1.elapsed().as_secs_f64() * 1e3;
        let a2 = snap_allocs();

        let platform = gpui_platform::current_platform(true);
        let text_system = platform.text_system();
        let tf0 = Instant::now();
        let af0 = snap_allocs();
        let _f_reg = text_system.font_id(&Font {
            family: SharedString::from(".SystemUIFont"),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        });
        let _f_med = text_system.font_id(&Font {
            family: SharedString::from(".SystemUIFont"),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::MEDIUM,
            style: FontStyle::Normal,
        });
        let font_ms = tf0.elapsed().as_secs_f64() * 1e3;
        let af1 = snap_allocs();

        println!(
            "METRIC startup_metal_and_fonts metal_first_ms={:.2} metal_first_allocs={} metal_second_ms={:.2} metal_second_allocs={} system_font_ms={:.2} system_font_allocs={}",
            cold_ms,
            a1.local_allocs - a0.local_allocs,
            second_ms,
            a2.local_allocs - a1.local_allocs,
            font_ms,
            af1.local_allocs - af0.local_allocs,
        );
    }
}

fn bench_image_ram_lifecycle() {
    let mut cx = make_context();
    let baseline = snap_allocs().live_bytes;
    let images: Vec<Arc<RenderImage>> = (0..48).map(|i| make_render_image(i as u8, 256)).collect();
    let window: WindowHandle<ImageGalleryView> = cx
        .open_offscreen_window(size(px(800.0), px(600.0)), |_window, cx| {
            cx.new(|_| ImageGalleryView {
                images,
                visible: true,
            })
        })
        .expect("open gallery");
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .expect("draw gallery");
    let peak_live_mb = (snap_allocs().live_bytes - baseline).max(0) as f64 / (1024.0 * 1024.0);

    let _ = window.update(&mut cx, |view, _, cx| {
        view.visible = false;
        view.images.clear();
        cx.notify();
    });
    for _ in 0..4 {
        let _ = cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        });
    }
    let after_drop_live_mb =
        (snap_allocs().live_bytes - baseline).max(0) as f64 / (1024.0 * 1024.0);
    println!(
        "METRIC image_ram_lifecycle peak_live_cpu_mb={:.2} after_drop_live_cpu_mb={:.2}",
        peak_live_mb, after_drop_live_mb
    );
}

fn main() {
    bench_startup_metal_and_fonts();
    bench_scroll_uniform_list();
    bench_scroll_div_rounded();
    bench_dashboard_retained(1, "dashboard_1_dirty");
    bench_dashboard_retained(6, "dashboard_6_dirty");
    bench_image_ram_lifecycle();
}
