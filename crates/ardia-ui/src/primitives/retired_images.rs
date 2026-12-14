use std::cell::RefCell;
use std::collections::HashSet;

use gpui::{App, ImageSource, Resource};

thread_local! {
    static QUEUE: RefCell<HashSet<Resource>> = RefCell::new(HashSet::new());
}

pub fn retire_resource(resource: Resource) {
    QUEUE.with(|queue| {
        queue.borrow_mut().insert(resource);
    });
}

pub fn unretire_resource(resource: &Resource) {
    QUEUE.with(|queue| {
        queue.borrow_mut().remove(resource);
    });
}

pub fn drain_retired(cx: &mut App) {
    let items = QUEUE.with(|queue| {
        let mut guard = queue.borrow_mut();
        if guard.is_empty() {
            return HashSet::new();
        }
        std::mem::take(&mut *guard)
    });
    for resource in items {
        let _ = ImageSource::take_resource_asset(&resource, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{
        AppContext, Image, ImageFormat, ImageSource, IntoElement, ParentElement, Render,
        RenderImage, Styled, Window, div, img, px,
    };

    fn red_png(pixel: [u8; 4]) -> Vec<u8> {
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba(pixel)))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    struct EncodedHost {
        image: Option<Arc<Image>>,
    }

    impl Render for EncodedHost {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let mut root = div().size(px(32.));
            if let Some(image) = self.image.clone() {
                root = root.child(img(image).size(px(16.)));
            }
            root
        }
    }

    struct RenderHost {
        image: Option<Arc<RenderImage>>,
    }

    impl Render for RenderHost {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let mut root = div().size(px(32.));
            if let Some(image) = self.image.clone() {
                root = root.child(img(ImageSource::Render(image)).size(px(16.)));
            }
            root
        }
    }

    fn redraw(window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext) {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    fn decoded_image(
        window: gpui::AnyWindowHandle,
        encoded: &Arc<Image>,
        cx: &mut gpui::TestAppContext,
    ) -> Arc<RenderImage> {
        cx.update_window(window, |_, window, cx| {
            Arc::clone(encoded).get_render_image(window, cx)
        })
        .unwrap()
        .expect("decoded render image")
    }

    fn atlas_has(
        window: gpui::AnyWindowHandle,
        render: &RenderImage,
        cx: &mut gpui::TestAppContext,
    ) -> bool {
        cx.update_window(window, |_, window, _| window.has_image_atlas_entry(render))
            .unwrap()
    }

    fn atlas_probe(id: gpui::ImageId) -> RenderImage {
        let mut probe = RenderImage::new(smallvec::smallvec![image::Frame::new(
            image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]))
        )]);
        probe.id = id;
        probe
    }

    #[gpui::test]
    fn shared_encoded_image_is_reclaimed_only_after_last_owner_drops_without_retiring(
        cx: &mut gpui::TestAppContext,
    ) {
        let bytes = red_png([255, 0, 0, 255]);
        let encoded = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));
        let sidebar_snapshot = Arc::clone(&encoded);
        let probe = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));

        let window = cx.add_window(|_, _| EncodedHost {
            image: Some(Arc::clone(&encoded)),
        });
        let handle: gpui::AnyWindowHandle = window.into();
        redraw(handle, cx);
        cx.run_until_parked();
        redraw(handle, cx);

        let decoded = decoded_image(handle, &encoded, cx);
        let check_probe = atlas_probe(decoded.id);
        cx.read(|cx| assert!(probe.is_asset_cached(cx)));
        assert!(atlas_has(handle, &decoded, cx));
        drop(decoded);

        window
            .update(cx, |host, _, cx| {
                host.image = None;
                cx.notify();
            })
            .unwrap();
        drop(encoded);
        redraw(handle, cx);
        cx.read(|cx| {
            assert!(
                probe.is_asset_cached(cx),
                "image still held by a sidebar snapshot must remain cached"
            );
        });

        drop(sidebar_snapshot);
        redraw(handle, cx);
        cx.read(|cx| {
            assert!(
                !probe.is_asset_cached(cx),
                "releasing the final owner must reclaim the decoded asset without a manual retire"
            );
        });
        assert!(
            !atlas_has(handle, &check_probe, cx),
            "atlas tile must be reclaimed after final drop"
        );
    }

    #[gpui::test]
    fn replacing_encoded_image_with_identical_bytes_keeps_cached_asset_and_atlas_entry(
        cx: &mut gpui::TestAppContext,
    ) {
        let bytes = red_png([0, 200, 40, 255]);
        let first = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));
        let probe = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));

        let window = cx.add_window(|_, _| EncodedHost {
            image: Some(Arc::clone(&first)),
        });
        let handle: gpui::AnyWindowHandle = window.into();
        redraw(handle, cx);
        cx.run_until_parked();
        redraw(handle, cx);

        let decoded = decoded_image(handle, &first, cx);
        let original_id = decoded.id;
        assert!(atlas_has(handle, &decoded, cx));
        drop(decoded);

        let second = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
        window
            .update(cx, |host, _, cx| {
                host.image = Some(Arc::clone(&second));
                cx.notify();
            })
            .unwrap();
        drop(first);
        redraw(handle, cx);

        let after_replace = decoded_image(handle, &second, cx);
        assert_eq!(
            after_replace.id, original_id,
            "identical replacement must reuse the existing decoded asset without blanking"
        );
        assert!(atlas_has(handle, &after_replace, cx));
        drop(after_replace);

        window
            .update(cx, |host, _, cx| {
                host.image = None;
                cx.notify();
            })
            .unwrap();
        drop(second);
        redraw(handle, cx);
        cx.read(|cx| assert!(!probe.is_asset_cached(cx)));
    }

    #[gpui::test]
    fn identical_replacement_keeps_decoded_asset_when_another_window_draws_first(
        cx: &mut gpui::TestAppContext,
    ) {
        let bytes = red_png([30, 90, 210, 255]);
        let first = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));
        let probe = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));

        let shown = cx.add_window(|_, _| EncodedHost {
            image: Some(Arc::clone(&first)),
        });
        let other = cx.add_window(|_, _| EncodedHost { image: None });
        let shown_handle: gpui::AnyWindowHandle = shown.into();
        let other_handle: gpui::AnyWindowHandle = other.into();
        redraw(shown_handle, cx);
        cx.run_until_parked();
        redraw(shown_handle, cx);
        redraw(other_handle, cx);

        let decoded = decoded_image(shown_handle, &first, cx);
        let original_id = decoded.id;
        drop(decoded);

        let second = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
        shown
            .update(cx, |host, _, _| {
                host.image = Some(Arc::clone(&second));
            })
            .unwrap();
        drop(first);
        other.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(other_handle, cx);
        cx.read(|cx| {
            assert!(
                probe.is_asset_cached(cx),
                "another window drawing before the replacement renders must not evict its decoded asset"
            );
        });

        shown.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(shown_handle, cx);
        let after_replace = decoded_image(shown_handle, &second, cx);
        assert_eq!(
            after_replace.id, original_id,
            "the replacement must reuse the decoded asset instead of decoding again"
        );
        drop(after_replace);

        shown
            .update(cx, |host, _, _| {
                host.image = None;
            })
            .unwrap();
        drop(second);
        other.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(other_handle, cx);
        cx.read(|cx| {
            assert!(
                probe.is_asset_cached(cx),
                "an orphaned image waits for the window that showed it to draw again"
            );
        });
        shown.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(shown_handle, cx);
        cx.read(|cx| assert!(!probe.is_asset_cached(cx)));
    }

    #[gpui::test]
    fn an_evicted_favicon_stays_in_the_atlas_until_its_last_frame_is_replaced(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::primitives::favicon::{BoundedLru, favicon_from_rgba};
        let mut icons = BoundedLru::new(1);
        let make = || {
            favicon_from_rgba(image::RgbaImage::from_pixel(
                2,
                2,
                image::Rgba([255, 0, 0, 255]),
            ))
        };
        icons.insert(1, make());
        let probe = atlas_probe(icons.get(&1).unwrap().id);
        let window = cx.add_window(|_, _| RenderHost {
            image: icons.get(&1).cloned(),
        });
        let handle = window.into();
        redraw(handle, cx);
        icons.insert(2, make());
        redraw(handle, cx);
        assert!(atlas_has(handle, &probe, cx));
        window
            .update(cx, |host, _, cx| {
                host.image = icons.get(&2).cloned();
                cx.notify();
            })
            .unwrap();
        redraw(handle, cx);
        assert!(!atlas_has(handle, &probe, cx));
        assert!(atlas_has(handle, icons.get(&2).unwrap(), cx));
    }

    #[gpui::test]
    fn direct_render_image_is_reclaimed_from_all_windows_after_last_owner_drops(
        cx: &mut gpui::TestAppContext,
    ) {
        let frame = image::Frame::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([20, 80, 255, 255]),
        ));
        let rendered = Arc::new(RenderImage::new(smallvec::smallvec![frame]));
        let id = rendered.id;

        let win_a = cx.add_window(|_, _| RenderHost {
            image: Some(Arc::clone(&rendered)),
        });
        let win_b = cx.add_window(|_, _| RenderHost {
            image: Some(Arc::clone(&rendered)),
        });
        let handle_a: gpui::AnyWindowHandle = win_a.into();
        let handle_b: gpui::AnyWindowHandle = win_b.into();
        redraw(handle_a, cx);
        redraw(handle_b, cx);

        let probe = atlas_probe(id);
        let probe_in = |handle: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            atlas_has(handle, &probe, cx)
        };
        assert!(probe_in(handle_a, cx));
        assert!(probe_in(handle_b, cx));

        win_a
            .update(cx, |host, _, cx| {
                host.image = None;
                cx.notify();
            })
            .unwrap();
        redraw(handle_a, cx);
        assert!(
            probe_in(handle_b, cx),
            "second window still displaying the image must keep its atlas entry"
        );

        win_b
            .update(cx, |host, _, _| {
                host.image = None;
            })
            .unwrap();
        drop(rendered);
        redraw(handle_a, cx);
        assert!(!probe_in(handle_a, cx));
        assert!(
            probe_in(handle_b, cx),
            "unredrawn second window keeps its tile until its own scene drops the sprite"
        );

        win_b.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(handle_b, cx);
        assert!(
            !probe_in(handle_b, cx),
            "second window must reclaim its deferred atlas entry on its next draw"
        );
    }

    struct OpacityGroupHost {
        image: Option<Arc<RenderImage>>,
    }

    impl Render for OpacityGroupHost {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let mut root = div().size(px(32.));
            if let Some(image) = self.image.clone() {
                root = root.child(
                    div()
                        .opacity(0.5)
                        .opacity_group()
                        .size(px(24.))
                        .child(img(ImageSource::Render(image)).size(px(16.))),
                );
            }
            root
        }
    }

    #[gpui::test]
    fn opacity_group_preserves_dropped_render_image_atlas_tile_until_removed(
        cx: &mut gpui::TestAppContext,
    ) {
        let frame = image::Frame::new(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 160, 20, 255]),
        ));
        let rendered = Arc::new(RenderImage::new(smallvec::smallvec![frame]));
        let id = rendered.id;

        let win_a = cx.add_window(|_, _| OpacityGroupHost {
            image: Some(Arc::clone(&rendered)),
        });
        let win_b = cx.add_window(|_, _| OpacityGroupHost {
            image: Some(Arc::clone(&rendered)),
        });
        let handle_a: gpui::AnyWindowHandle = win_a.into();
        let handle_b: gpui::AnyWindowHandle = win_b.into();
        redraw(handle_a, cx);
        redraw(handle_b, cx);

        let probe = atlas_probe(id);
        let probe_in = |handle: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            atlas_has(handle, &probe, cx)
        };
        assert!(probe_in(handle_a, cx));
        assert!(probe_in(handle_b, cx));

        win_a
            .update(cx, |host, _, cx| {
                host.image = None;
                cx.notify();
            })
            .unwrap();
        win_b
            .update(cx, |host, _, _| {
                host.image = None;
            })
            .unwrap();
        drop(rendered);

        redraw(handle_a, cx);
        assert!(!probe_in(handle_a, cx));
        assert!(
            probe_in(handle_b, cx),
            "atlas tile referenced by an opacity group in another window must stay live until that window redraws"
        );

        win_b.update(cx, |_, _, cx| cx.notify()).unwrap();
        redraw(handle_b, cx);
        assert!(
            !probe_in(handle_b, cx),
            "atlas tile must be reclaimed once the opacity group stops rendering it"
        );
    }
}
