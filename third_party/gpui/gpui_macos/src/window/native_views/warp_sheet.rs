use super::mesh::{self, MeshVertex};
use gpui::{Bounds, Pixels, Point};
use objc2::{class, msg_send, runtime::AnyObject};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::ptr;

const UNDERLAY_LAYER_NAME: &str = "GPUINativeViewWarpUnderlay";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LayerSpace {
    pub origin: [f64; 2],
    pub size: [f64; 2],
    pub top_down: bool,
}

impl LayerSpace {
    pub fn unit(&self, gpui_frame: [f64; 4], to: Point<Pixels>) -> [f64; 2] {
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let (width, height) = (self.size[0].max(1e-6), self.size[1].max(1e-6));
        let x = (gpui_x + points(to.x) - self.origin[0]) / width;
        let up = (gpui_y + gpui_height - points(to.y) - self.origin[1]) / height;
        [x, if self.top_down { 1. - up } else { up }]
    }

    pub fn of_window_rect(bounds: Bounds<Pixels>, gpui_frame: [f64; 4], top_down: bool) -> Self {
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let (width, height) = (points(bounds.size.width), points(bounds.size.height));
        Self {
            origin: [
                gpui_x + points(bounds.origin.x),
                gpui_y + gpui_height - points(bounds.origin.y) - height,
            ],
            size: [width, height],
            top_down,
        }
    }
}

fn points(value: Pixels) -> f64 {
    f64::from(f32::from(value))
}

pub(super) fn grid_vertices(
    space: &LayerSpace,
    gpui_frame: [f64; 4],
    to: &[Point<Pixels>],
    rows: usize,
    columns: usize,
) -> Vec<MeshVertex> {
    let stride = columns + 1;
    to.iter()
        .enumerate()
        .map(|(index, to)| {
            let (row, column) = (index / stride, index % stride);
            let down = row as f64 / rows as f64;
            let [x, y] = space.unit(gpui_frame, *to);
            MeshVertex {
                from: [
                    column as f64 / columns as f64,
                    if space.top_down { down } else { 1. - down },
                ],
                to: [x, y, 0.],
            }
        })
        .collect()
}

pub(super) fn frame_in(parent: &LayerSpace, child: &LayerSpace) -> [f64; 4] {
    let x = child.origin[0] - parent.origin[0];
    let up = child.origin[1] - parent.origin[1];
    let y = if parent.top_down {
        parent.size[1] - up - child.size[1]
    } else {
        up
    };
    [x, y, child.size[0], child.size[1]]
}

fn underlay_layer(container_layer: *mut AnyObject) -> Option<*mut AnyObject> {
    let sublayers: *mut AnyObject = unsafe { msg_send![container_layer, sublayers] };
    if sublayers.is_null() {
        return None;
    }
    let count: usize = unsafe { msg_send![sublayers, count] };
    (0..count)
        .map(|index| -> *mut AnyObject { unsafe { msg_send![sublayers, objectAtIndex: index] } })
        .find(|layer| {
            let name: *mut NSString = unsafe { msg_send![*layer, name] };
            !name.is_null() && unsafe { &*name }.to_string() == UNDERLAY_LAYER_NAME
        })
}

fn underlay_image(image: &image::RgbaImage) -> Option<impl std::ops::Deref<Target = CGImage>> {
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow,
        CGBitmapContextGetData, CGColorSpace, CGImageAlphaInfo, kCGColorSpaceSRGB,
    };
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width == 0 || height == 0 {
        return None;
    }
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let context = unsafe {
        CGBitmapContextCreate(
            ptr::null_mut(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    let row = CGBitmapContextGetBytesPerRow(Some(&context));
    if data.is_null() || row < width * 4 {
        return None;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(data, row * height) };
    for (y, source) in image.as_raw().chunks_exact(width * 4).enumerate() {
        pixels[y * row..y * row + width * 4].copy_from_slice(source);
    }
    CGBitmapContextCreateImage(Some(&context))
}

pub(super) struct SheetUnderlay<'a> {
    pub underlay: &'a gpui::NativeViewUnderlay,
    pub container: LayerSpace,
    pub gpui_frame: [f64; 4],
    pub rows: usize,
    pub columns: usize,
    pub opacity: f64,
    pub image_changed: bool,
}

pub(super) fn place(container_layer: *mut AnyObject, sheet: SheetUnderlay<'_>) {
    if container_layer.is_null() {
        return;
    }
    let existing = underlay_layer(container_layer);
    let layer = existing.unwrap_or_else(|| {
        let layer: *mut AnyObject = unsafe { msg_send![class!(CALayer), layer] };
        let name = NSString::from_str(UNDERLAY_LAYER_NAME);
        unsafe {
            let _: () = msg_send![layer, setName: &*name];
            let _: () = msg_send![container_layer, insertSublayer: layer, atIndex: 0u32];
        }
        layer
    });
    let underlay = sheet.underlay;
    if (sheet.image_changed || existing.is_none())
        && let Some(image) = underlay_image(&underlay.image)
    {
        let image: *const CGImage = &*image;
        unsafe {
            let _: () = msg_send![layer, setContents: image.cast::<AnyObject>()];
        }
    }
    let space =
        LayerSpace::of_window_rect(underlay.bounds, sheet.gpui_frame, sheet.container.top_down);
    let [x, y, width, height] = frame_in(&sheet.container, &space);
    let scale = f64::from(underlay.image.width()) / width.max(1e-6);
    unsafe {
        let _: () =
            msg_send![layer, setFrame: NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))];
        let _: () = msg_send![layer, setContentsScale: scale];
        let _: () = msg_send![layer, setOpacity: sheet.opacity as f32];
    }
    let vertices = grid_vertices(
        &space,
        sheet.gpui_frame,
        &underlay.to,
        sheet.rows,
        sheet.columns,
    );
    if !mesh::apply(layer, &vertices, sheet.rows, sheet.columns) {
        remove(container_layer);
    }
}

pub(super) fn remove(container_layer: *mut AnyObject) {
    if container_layer.is_null() {
        return;
    }
    if let Some(layer) = underlay_layer(container_layer) {
        mesh::clear(layer);
        let _: () = unsafe { msg_send![layer, removeFromSuperlayer] };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn a_sheet_maps_window_points_into_its_own_unit_square_either_way_up() {
        let frame = [0., 0., 800., 600.];
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(200.), px(100.)));
        for top_down in [false, true] {
            let space = LayerSpace::of_window_rect(bounds, frame, top_down);
            assert_eq!(space.origin, [100., 450.]);
            let top_left = space.unit(frame, point(px(100.), px(50.)));
            let bottom_right = space.unit(frame, point(px(300.), px(150.)));
            if top_down {
                assert_eq!((top_left, bottom_right), ([0., 0.], [1., 1.]));
            } else {
                assert_eq!((top_left, bottom_right), ([0., 1.], [1., 0.]));
            }
        }
    }

    #[test]
    fn an_unwarped_grid_maps_each_vertex_onto_itself() {
        let frame = [0., 0., 800., 600.];
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(200.), px(100.)));
        for top_down in [false, true] {
            let space = LayerSpace::of_window_rect(bounds, frame, top_down);
            let to: Vec<_> = (0..=2)
                .flat_map(|row| {
                    (0..=1).map(move |column| {
                        point(px(100. + 200. * column as f32), px(50. + 50. * row as f32))
                    })
                })
                .collect();
            for vertex in grid_vertices(&space, frame, &to, 2, 1) {
                assert!((vertex.from[0] - vertex.to[0]).abs() < 1e-9);
                assert!((vertex.from[1] - vertex.to[1]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_sheet_sits_in_its_container_by_the_container_s_own_axis() {
        let frame = [0., 0., 800., 600.];
        let stage = Bounds::new(point(px(0.), px(40.)), size(px(800.), px(560.)));
        let sheet = Bounds::new(point(px(100.), px(50.)), size(px(200.), px(100.)));
        let up = frame_in(
            &LayerSpace::of_window_rect(stage, frame, false),
            &LayerSpace::of_window_rect(sheet, frame, false),
        );
        assert_eq!(up, [100., 450., 200., 100.]);
        let down = frame_in(
            &LayerSpace::of_window_rect(stage, frame, true),
            &LayerSpace::of_window_rect(sheet, frame, true),
        );
        assert_eq!(down, [100., 10., 200., 100.]);
    }
}
