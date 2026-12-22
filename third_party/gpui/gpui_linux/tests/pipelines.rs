#![cfg(any(target_os = "linux", target_os = "freebsd"))]

#[path = "../../gpui_wgpu/src/fast/deferred.rs"]
mod deferred;

use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use deferred::{Deferred, Warmup};
use gpui::{
    AtlasKey, AtlasTile, Bounds, ContentMask, Corners, DevicePixels, FontId, GlyphId, Hsla,
    ImageId, MonochromeSprite, PaintedPath, PathBuilder, PlatformHeadlessRenderer as _,
    PolychromeSprite, Quad, RenderGlyphParams, RenderImageParams, ScaledPixels, Scene, Shadow,
    Size, SubpixelSprite, TransformationMatrix, Underline, point, px, rgba, size,
};
use gpui_wgpu::{WgpuHeadlessRenderer, pipelines_built_on_this_thread};

const KINDS: [Kind; 7] = [
    Kind::Quad,
    Kind::Shadow,
    Kind::Path,
    Kind::Underline,
    Kind::Glyph,
    Kind::SubpixelGlyph,
    Kind::Image,
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Quad,
    Shadow,
    Path,
    Underline,
    Glyph,
    SubpixelGlyph,
    Image,
}

fn renderer() -> Option<WgpuHeadlessRenderer> {
    match WgpuHeadlessRenderer::new() {
        Ok(renderer) => Some(renderer),
        Err(error) => {
            assert!(
                std::env::var_os("CI").is_none()
                    || std::env::var_os("ARDIA_ALLOW_NO_GPU_TESTS").is_some(),
                "the pipeline tests need a headless renderer in CI: {error:#}"
            );
            eprintln!("skipped: no wgpu adapter ({error:#})");
            None
        }
    }
}

fn window() -> Size<DevicePixels> {
    size(DevicePixels(96), DevicePixels(80))
}

fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
    Bounds {
        origin: point(ScaledPixels(x), ScaledPixels(y)),
        size: size(ScaledPixels(width), ScaledPixels(height)),
    }
}

fn tile(renderer: &WgpuHeadlessRenderer, key: AtlasKey, bytes_per_pixel: u32) -> AtlasTile {
    let bytes = (0..16 * 16 * bytes_per_pixel)
        .map(|index| (index * 37 % 256) as u8 | 0x40)
        .collect::<Vec<_>>();
    renderer
        .sprite_atlas()
        .get_or_insert_with(key, &mut || {
            Ok(Some((
                size(DevicePixels(16), DevicePixels(16)),
                Cow::Owned(bytes.clone()),
            )))
        })
        .expect("the tile uploads")
        .expect("the tile exists")
}

fn glyph(renderer: &WgpuHeadlessRenderer, subpixel: bool) -> AtlasTile {
    let key = AtlasKey::Glyph(RenderGlyphParams {
        font_id: FontId(9_999),
        glyph_id: GlyphId(1),
        font_size: px(12.),
        subpixel_variant: point(0, 0),
        scale_factor: 1.,
        is_emoji: false,
        subpixel_rendering: subpixel,
        dilation: 0,
    });
    tile(renderer, key, if subpixel { 4 } else { 1 })
}

fn scene(renderer: &WgpuHeadlessRenderer, kinds: &[Kind]) -> Scene {
    let canvas = area(0., 0., 96., 80.);
    let content_mask = ContentMask { bounds: canvas };
    let ink = Hsla::from(rgba(0x2060c0ff));
    let mut scene = Scene::default();
    scene.insert_primitive(Quad {
        bounds: canvas,
        content_mask,
        background: Hsla::from(rgba(0xf0e0d0ff)).into(),
        ..Default::default()
    });
    for kind in kinds {
        match kind {
            Kind::Quad => scene.insert_primitive(Quad {
                bounds: area(4., 4., 20., 20.),
                content_mask,
                background: ink.into(),
                corner_radii: Corners::all(ScaledPixels(6.)),
                ..Default::default()
            }),
            Kind::Shadow => scene.insert_primitive(Shadow {
                order: 0,
                blur_radius: ScaledPixels(4.),
                bounds: area(18., 0., 44., 44.),
                corner_radii: Corners::default(),
                content_mask,
                color: ink,
                shape_bounds: area(30., 12., 20., 20.),
                shape_corner_radii: Corners::all(ScaledPixels(4.)),
                inset: false.into(),
                knockout: 0,
            }),
            Kind::Path => {
                let mut path = PathBuilder::fill();
                path.move_to(point(px(56.), px(4.)));
                path.line_to(point(px(84.), px(10.)));
                path.curve_to(point(px(60.), px(30.)), point(px(90.), px(28.)));
                path.line_to(point(px(56.), px(4.)));
                scene.insert_primitive(PaintedPath::new(
                    path.build().expect("a path"),
                    1.,
                    ContentMask {
                        bounds: canvas.map(|value| px(value.0)),
                    },
                    ink.into(),
                ));
            }
            Kind::Underline => scene.insert_primitive(Underline {
                order: 0,
                pad: 0,
                bounds: area(4., 34., 60., 8.),
                content_mask,
                color: ink,
                thickness: ScaledPixels(2.),
                wavy: true.into(),
            }),
            Kind::Glyph => scene.insert_primitive(MonochromeSprite {
                order: 0,
                animation: Default::default(),
                bounds: area(4., 50., 16., 16.),
                content_mask,
                color: ink,
                tile: glyph(renderer, false),
                transformation: TransformationMatrix::unit(),
            }),
            Kind::SubpixelGlyph => scene.insert_primitive(SubpixelSprite {
                order: 0,
                pad: 0,
                bounds: area(28., 50., 16., 16.),
                content_mask,
                color: ink,
                tile: glyph(renderer, true),
                transformation: TransformationMatrix::unit(),
            }),
            Kind::Image => scene.insert_primitive(PolychromeSprite {
                order: 0,
                pad: 0,
                grayscale: false.into(),
                opacity: 1.,
                bounds: area(52., 50., 16., 16.),
                content_mask,
                corner_radii: Corners::all(ScaledPixels(4.)),
                tile: tile(
                    renderer,
                    AtlasKey::Image(RenderImageParams {
                        image_id: ImageId(9_999),
                        frame_index: 0,
                        half_float: false,
                    }),
                    4,
                ),
            }),
        }
    }
    scene.finish();
    scene
}

fn built_while(work: impl FnOnce()) -> usize {
    let before = pipelines_built_on_this_thread();
    work();
    pipelines_built_on_this_thread() - before
}

#[test]
fn a_frame_builds_only_the_pipelines_it_draws_with() {
    let mut ready = None;
    assert_eq!(built_while(|| ready = renderer()), 0, "before any frame");
    let Some(mut renderer) = ready else {
        return;
    };
    let mut draw = |kinds: &[Kind]| {
        let scene = scene(&renderer, kinds);
        built_while(|| {
            renderer
                .render_scene(&scene, window())
                .expect("the frame draws");
        })
    };
    assert_eq!(draw(&[]), 2, "opaque and blended quads");
    assert_eq!(draw(&[Kind::Quad]), 0, "more quads");
    for kind in [
        Kind::Shadow,
        Kind::Path,
        Kind::Underline,
        Kind::Glyph,
        Kind::Image,
    ] {
        assert_eq!(draw(&[kind]), 1, "the first {kind:?}");
        assert_eq!(draw(&[kind]), 0, "the second {kind:?}");
    }
}

#[test]
fn the_first_frame_with_new_content_draws_all_of_it() {
    let Some(mut warm) = renderer() else {
        return;
    };
    let mut warm_image = |kinds: &[Kind]| {
        let scene = scene(&warm, kinds);
        warm.render_scene_to_image(&scene, window())
            .expect("the warm frame draws")
    };
    warm_image(&KINDS);
    let empty = warm_image(&[]);
    let mut cases = KINDS.iter().map(std::slice::from_ref).collect::<Vec<_>>();
    cases.push(&KINDS);
    for kinds in cases {
        let mut fresh = renderer().expect("another renderer on the same device");
        let scene = scene(&fresh, kinds);
        let first = fresh
            .render_scene_to_image(&scene, window())
            .expect("the first frame draws");
        assert!(first != empty, "{kinds:?} shows in the first frame");
        assert!(
            first == warm_image(kinds),
            "{kinds:?} looks the same in a first frame as in a later one"
        );
    }
}

#[test]
fn a_build_that_panics_on_the_worker_runs_again_where_it_is_needed() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let value = Deferred::new(Box::new({
        let attempts = Arc::clone(&attempts);
        move || {
            assert!(attempts.fetch_add(1, Ordering::SeqCst) > 0, "a lost build");
            7
        }
    }));
    let worker = Warmup::start(vec![Arc::clone(&value)]).expect("a worker");
    while attempts.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    drop(worker);
    assert_eq!(**value, 7);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[test]
fn restarting_the_worker_neither_waits_nor_builds_the_old_list() {
    let (started, building) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let slow = Deferred::new(Box::new(move || {
        started.send(()).expect("the test listens");
        gate.lock().unwrap().recv().expect("the test lets go");
    }));
    let old_builds = Arc::new(AtomicUsize::new(0));
    let old = Deferred::new(Box::new({
        let old_builds = Arc::clone(&old_builds);
        move || {
            old_builds.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let worker = Warmup::start(vec![slow, old]).expect("a worker");
    building.recv().expect("the worker starts");
    let (built, new) = mpsc::channel();
    let next = Deferred::new(Box::new(move || {
        built.send(()).expect("the test listens");
    }));
    let worker = worker.restart(vec![next]).expect("another worker");
    release.send(()).expect("the old build still waits");
    new.recv().expect("the new list builds");
    drop(worker);
    assert_eq!(old_builds.load(Ordering::SeqCst), 0);
}
