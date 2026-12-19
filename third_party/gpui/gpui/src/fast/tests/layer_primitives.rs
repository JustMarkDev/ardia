use super::{insert_clipped, translate_primitive};
use crate::fast::{
    layers::paint::Viewports,
    tests::layers::{glyph, quad, sp},
};
use crate::{
    Bounds, ScaledPixels, Scene, SubpixelSprite, point,
    scene::{PaintOperation, Primitive, TransformationMatrix},
};

fn sprites(
    bounds: Bounds<ScaledPixels>,
    mask: Bounds<ScaledPixels>,
    transformation: TransformationMatrix,
) -> [Primitive; 2] {
    let mut mono = glyph(bounds);
    mono.content_mask.bounds = mask;
    mono.transformation = transformation;
    let subpixel = SubpixelSprite {
        order: mono.order,
        pad: 0,
        bounds,
        content_mask: mono.content_mask,
        tile: mono.tile,
        color: mono.color,
        transformation,
    };
    [mono.into(), subpixel.into()]
}

#[test]
fn clipped_text_matches_general_translation() {
    let viewport = sp(0., 0., 20., 20.);
    let viewports = Viewports {
        snapped: viewport,
        exact: viewport,
    };
    let delta = point(ScaledPixels(1.5), ScaledPixels(-3.25));
    for transformation in [
        TransformationMatrix::unit(),
        TransformationMatrix {
            rotation_scale: [[0., -1.], [1., 0.]],
            translation: [12., 5.],
        },
    ] {
        for (y, mask_x, in_layer) in [
            (-15., 2., false),
            (-0.75, 2., false),
            (0., 2., false),
            (12., 2., false),
            (12., 2., true),
            (12., 10., false),
            (23., 2., false),
            (23.25, 2., false),
            (40., 2., false),
        ] {
            let mut actual = Scene::default();
            let mut expected = Scene::default();
            if in_layer {
                actual.push_layer(viewport);
                expected.push_layer(viewport);
            }
            let bounds = sp(1., y, 4., 4.);
            let mask = sp(mask_x, -5., 15., 35.);
            for p in sprites(bounds, mask, transformation) {
                insert_clipped(&mut actual, &p, delta, &viewports);
                let mut moved = translate_primitive(&p, delta);
                let mask = match &mut moved {
                    Primitive::MonochromeSprite(s) => &mut s.content_mask,
                    Primitive::SubpixelSprite(s) => &mut s.content_mask,
                    _ => unreachable!(),
                };
                mask.bounds = mask.bounds.intersect(&viewport);
                expected.insert_primitive(moved);
            }
            if in_layer {
                actual.pop_layer();
                expected.pop_layer();
            }
            let text = |op: &PaintOperation| match op {
                PaintOperation::Primitive(Primitive::MonochromeSprite(s)) => Some((0, s.order)),
                PaintOperation::Primitive(Primitive::SubpixelSprite(s)) => Some((1, s.order)),
                _ => None,
            };
            assert_eq!(actual.describe(), expected.describe());
            let transforms = |scene: &Scene| {
                (
                    scene.monochrome_sprites.first().map(|s| s.transformation),
                    scene.subpixel_sprites.first().map(|s| s.transformation),
                )
            };
            assert_eq!(transforms(&actual), transforms(&expected));
            assert!(
                actual
                    .paint_operations
                    .iter()
                    .map(text)
                    .eq(expected.paint_operations.iter().map(text))
            );
        }
    }
}

#[test]
fn nested_text_keeps_the_parent_order_across_disjoint_ranges() {
    let viewport = sp(0., 0., 20., 20.);
    let viewports = Viewports {
        snapped: viewport,
        exact: viewport,
    };
    let [mono, subpixel] = sprites(viewport, viewport, TransformationMatrix::unit());
    let delta = point(ScaledPixels(0.), ScaledPixels(-1.));
    let paint = |scene: &mut Scene| {
        scene.push_layer(viewport);
        insert_clipped(scene, &mono, delta, &viewports);
        scene.push_layer(viewport);
        scene.insert_primitive(crate::Quad {
            order: 99,
            ..quad(viewport)
        });
        insert_clipped(scene, &mono, delta, &viewports);
        scene.pop_layer();
        insert_clipped(scene, &subpixel, delta, &viewports);
        scene.pop_layer();
    };
    let mut scene = Scene::default();
    paint(&mut scene);
    scene.finish();
    assert_eq!(scene.monochrome_sprites.len(), 2);
    assert_eq!(scene.subpixel_sprites.len(), 1);
    let parent = scene.subpixel_sprites[0].order;
    let child = scene.quads[0].order;
    assert!(child > parent);
    assert_eq!(scene.monochrome_sprites[0].order, parent);
    assert_eq!(scene.monochrome_sprites[1].order, child);
    let mut recording = Scene::default();
    recording.fast_purpose = crate::fast::scene::ScenePurpose::RowRecording;
    recording.replay(0..scene.len(), &scene);
    assert!(recording.monochrome_sprites.is_empty());
    assert!(recording.subpixel_sprites.is_empty());
    assert!(recording.quads.is_empty());
    assert_eq!(recording.len(), scene.len());
    let mut direct = Scene::default();
    direct.fast_purpose = crate::fast::scene::ScenePurpose::RowRecording;
    paint(&mut direct);
    let orders = direct.paint_operations.iter().filter_map(|op| match op {
        PaintOperation::Primitive(Primitive::MonochromeSprite(sprite)) => Some(sprite.order),
        PaintOperation::Primitive(Primitive::SubpixelSprite(sprite)) => Some(sprite.order),
        PaintOperation::Primitive(Primitive::Quad(quad)) => Some(quad.order),
        _ => None,
    });
    assert!(orders.eq([99; 4]));

    for source in [&scene, &recording, &direct] {
        let mut frame = Scene::default();
        frame.replay(0..source.len(), source);
        frame.finish();
        assert_eq!(frame.describe(), scene.describe());
    }
}

#[test]
fn layer_text_respects_fallback_capture() {
    let viewport = sp(0., 0., 20., 20.);
    let viewports = Viewports {
        snapped: viewport,
        exact: viewport,
    };
    let mut scene = Scene::default();
    scene.push_layer(viewport);
    scene.start_capture();
    let delta = point(ScaledPixels(0.), ScaledPixels(0.));
    for sprite in sprites(viewport, viewport, TransformationMatrix::unit()) {
        let mut rest = std::iter::empty().peekable();
        assert!(!scene.insert_text_run(&sprite, &mut rest, delta, viewport));
        insert_clipped(&mut scene, &sprite, delta, &viewports);
    }
    assert!(matches!(
        scene.finish_capture().as_slice(),
        [Primitive::MonochromeSprite(_), Primitive::SubpixelSprite(_)]
    ));
    scene.pop_layer();
    assert!(scene.monochrome_sprites.is_empty());
    assert!(scene.subpixel_sprites.is_empty());
}
