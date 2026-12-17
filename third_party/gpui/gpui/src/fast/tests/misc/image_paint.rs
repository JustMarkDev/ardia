#![allow(clippy::arc_with_non_send_sync)]

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::Result;

use crate::{
    AppContext as _, AtlasKey, AtlasTile, Bounds, ContentMask, Context, Corners, DevicePixels,
    IntoElement, PlatformAtlas, Radians, Render, RenderImage, Size, Styled as _, TestAppContext,
    Window, canvas, point, px, size,
};

struct CountingAtlas {
    inner: Arc<dyn PlatformAtlas>,
    lookups: Arc<AtomicUsize>,
}

impl PlatformAtlas for CountingAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        if matches!(key, AtlasKey::Image(_)) {
            self.lookups.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.get_or_insert_with(key, build)
    }

    fn remove(&self, key: &AtlasKey) {
        self.inner.remove(key);
    }
}

struct PaintView(Rc<dyn Fn(&mut Window)>);

impl Render for PaintView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let paint = self.0.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                paint(window);
            },
        )
        .size_full()
    }
}

#[crate::test]
fn test_paint_image_skips_missing_atlas_tile(cx: &mut TestAppContext) {
    struct MissingThenPresentAtlas {
        inner: Arc<dyn PlatformAtlas>,
        allow_tile: Arc<AtomicBool>,
    }

    impl PlatformAtlas for MissingThenPresentAtlas {
        fn get_or_insert_with<'a>(
            &self,
            key: AtlasKey,
            build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
        ) -> Result<Option<AtlasTile>> {
            if !self.allow_tile.load(Ordering::SeqCst) {
                return Ok(None);
            }
            self.inner.get_or_insert_with(key, build)
        }

        fn remove(&self, key: &AtlasKey) {
            self.inner.remove(key);
        }
    }

    let allow_tile = Arc::new(AtomicBool::new(false));
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])),
    )]));
    let painted = image.clone();
    let view_window = cx.add_window(|window, _| {
        window.sprite_atlas = Arc::new(MissingThenPresentAtlas {
            inner: window.sprite_atlas.clone(),
            allow_tile: allow_tile.clone(),
        });
        PaintView(Rc::new(move |window| {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(8.), px(8.)));
            window
                .paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    painted.clone(),
                    0,
                    false,
                )
                .unwrap();
        }))
    });

    cx.update_window(view_window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        assert!(window.rendered_frame.scene.polychrome_sprites.is_empty());

        allow_tile.store(true, Ordering::SeqCst);
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(window.rendered_frame.scene.polychrome_sprites.len(), 1);
    })
    .unwrap();
}

#[crate::test]
fn test_fully_clipped_images_skip_atlas_and_paint_recording(cx: &mut TestAppContext) {
    let lookups = Arc::new(AtomicUsize::new(0));
    let view_lookups = lookups.clone();
    let (_, cx) = cx.add_window_view(|window, _| {
        window.sprite_atlas = Arc::new(CountingAtlas {
            inner: window.sprite_atlas.clone(),
            lookups: lookups.clone(),
        });
        PaintView(Rc::new(move |window| {
            let mask = ContentMask {
                bounds: Bounds::new(point(px(0.), px(0.)), size(px(16.), px(16.))),
            };
            window.with_content_mask(Some(mask), |window| {
                for (left, visible) in [(12., true), (16., false), (20., false)] {
                    let image = Arc::new(RenderImage::new(vec![image::Frame::new(
                        image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255])),
                    )]));
                    let bounds = Bounds::new(point(px(left), px(0.)), size(px(8.), px(8.)));
                    let before_lookups = view_lookups.load(Ordering::SeqCst);
                    let sprites = window.next_frame.scene.polychrome_sprites.len();

                    window
                        .paint_image(bounds, bounds, Corners::default(), image, 0, false)
                        .unwrap();

                    assert_eq!(
                        view_lookups.load(Ordering::SeqCst) - before_lookups,
                        usize::from(visible),
                        "atlas lookup at x={left}"
                    );
                    assert_eq!(
                        window.next_frame.scene.polychrome_sprites.len() - sprites,
                        usize::from(visible),
                        "sprite at x={left}"
                    );
                }
            });
        }))
    });

    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[crate::test]
fn test_rotated_partially_visible_image_is_not_culled(cx: &mut TestAppContext) {
    let lookups = Arc::new(AtomicUsize::new(0));
    let view_lookups = lookups.clone();
    let (_, cx) = cx.add_window_view(|window, _| {
        window.sprite_atlas = Arc::new(CountingAtlas {
            inner: window.sprite_atlas.clone(),
            lookups: lookups.clone(),
        });
        PaintView(Rc::new(move |window| {
            let mask = ContentMask {
                bounds: Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.))),
            };
            window.with_content_mask(Some(mask), |window| {
                window.with_rotation(
                    point(px(0.), px(0.)),
                    Radians(std::f32::consts::FRAC_PI_2),
                    |window| {
                        for (top, visible) in [(5., true), (30., false)] {
                            let image = Arc::new(RenderImage::new(vec![image::Frame::new(
                                image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 255, 255])),
                            )]));
                            let bounds =
                                Bounds::new(point(px(30.), px(top)), size(px(40.), px(10.)));
                            let before_lookups = view_lookups.load(Ordering::SeqCst);
                            let sprites = window.next_frame.scene.polychrome_sprites.len();

                            window
                                .paint_image(bounds, bounds, Corners::default(), image, 0, false)
                                .unwrap();

                            assert_eq!(
                                view_lookups.load(Ordering::SeqCst) - before_lookups,
                                usize::from(visible),
                                "rotated atlas lookup at y={top}"
                            );
                            assert_eq!(
                                window.next_frame.scene.polychrome_sprites.len() - sprites,
                                usize::from(visible),
                                "rotated sprite at y={top}"
                            );
                        }
                    },
                );
            });
        }))
    });

    cx.update(|window, cx| window.draw(cx).clear(cx));
}
