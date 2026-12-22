use std::ffi::CString;
use std::ptr::null_mut;

use ardia_ui::icon_picker::symbols::{SymbolRequest, SymbolWeight};
use ardia_ui::primitives::symbol_glyphs::{SymbolMask, SymbolRaster, ink_offset};
use objc2::encode::{Encode, Encoding};
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Rect {
    origin: Point,
    size: Size,
}

unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

const COMPOSITE_SOURCE_IN: usize = 3;
const PNG_FILE_TYPE: usize = 4;
const PIXEL_SCALE: f64 = 2.0;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSRectFillUsingOperation(rect: Rect, operation: usize);
}

fn font_weight(weight: SymbolWeight) -> f64 {
    match weight {
        SymbolWeight::Regular => 0.0,
        SymbolWeight::Medium => 0.23,
        SymbolWeight::Semibold => 0.3,
        SymbolWeight::Bold => 0.4,
    }
}

unsafe fn ns_string(text: &str) -> *mut AnyObject {
    let Ok(text) = CString::new(text) else {
        return null_mut();
    };
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

pub(crate) fn make_shared_clear_color() {
    autoreleasepool(|_| {
        let _: *mut AnyObject = unsafe { msg_send![class!(NSColor), clearColor] };
    });
}

pub(crate) fn render(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
    autoreleasepool(|_| unsafe { draw(request) })
}

pub(crate) fn mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
    autoreleasepool(|_| unsafe { draw_mask(raster, fit) })
}

unsafe fn configured_symbol(name: &str, point_size: f32, weight: SymbolWeight) -> *mut AnyObject {
    unsafe {
        let name = ns_string(name);
        if name.is_null() {
            return null_mut();
        }
        let base: *mut AnyObject = msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: name,
            accessibilityDescription: null_mut::<AnyObject>()
        ];
        if base.is_null() {
            return null_mut();
        }
        let config: *mut AnyObject = msg_send![
            class!(NSImageSymbolConfiguration),
            configurationWithPointSize: f64::from(point_size),
            weight: font_weight(weight)
        ];
        if config.is_null() {
            base
        } else {
            msg_send![base, imageWithSymbolConfiguration: config]
        }
    }
}

unsafe fn draw_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
    unsafe {
        let image = configured_symbol(raster.name, raster.point_size, raster.weight);
        if image.is_null() {
            return None;
        }
        let natural: Size = msg_send![image, size];
        let scale = f64::from(raster.scale);
        let fit = f64::from(fit);
        if !(natural.width > 0.0 && natural.height > 0.0 && scale > 0.0 && fit > 0.0) {
            return None;
        }
        let glyph = Size {
            width: natural.width * fit.min(1.0),
            height: natural.height * fit.min(1.0),
        };
        let wide = (glyph.width * scale).ceil().clamp(1.0, 4096.0) as isize;
        let high = (glyph.height * scale).ceil().clamp(1.0, 4096.0) as isize;
        let space = ns_string("NSDeviceRGBColorSpace");
        let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let rep: *mut AnyObject = msg_send![
            allocated,
            initWithBitmapDataPlanes: null_mut::<*mut u8>(),
            pixelsWide: wide,
            pixelsHigh: high,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: space,
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize
        ];
        if rep.is_null() {
            return None;
        }
        let cell = Size {
            width: wide as f64 / scale,
            height: high as f64 / scale,
        };
        let _: () = msg_send![rep, setSize: cell];
        let context: *mut AnyObject =
            msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
        if context.is_null() {
            let _: () = msg_send![rep, release];
            return None;
        }
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
        let frame = Rect {
            origin: Point {
                x: 0.0,
                y: cell.height - glyph.height,
            },
            size: glyph,
        };
        let _: () = msg_send![image, drawInRect: frame];
        let _: () = msg_send![context, flushGraphics];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let data: *const u8 = msg_send![rep, bitmapData];
        let row: isize = msg_send![rep, bytesPerRow];
        let (wide, high) = (wide as usize, high as usize);
        let alpha = if data.is_null() || (row as usize) < wide * 4 {
            None
        } else {
            let bytes = std::slice::from_raw_parts(data, row as usize * high);
            Some(
                bytes
                    .chunks_exact(row as usize)
                    .flat_map(|line| {
                        line[..wide * 4]
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|pixel| pixel[3])
                    })
                    .collect::<Vec<u8>>(),
            )
        };
        let _: () = msg_send![rep, release];
        let alpha = alpha?;
        let (width, height) = (glyph.width as f32, glyph.height as f32);
        let ink_offset = ink_offset(&alpha, wide, high, raster.scale, width, height);
        Some(SymbolMask {
            pixels_wide: wide as u32,
            pixels_high: high as u32,
            alpha,
            width,
            height,
            ink_offset,
        })
    }
}

#[cfg(test)]
pub fn image_view_ink_width(
    raster: &SymbolRaster<'_>,
    frame_width: f64,
    frame_height: f64,
) -> Option<f32> {
    autoreleasepool(|_| unsafe {
        let image = configured_symbol(raster.name, raster.point_size, raster.weight);
        if image.is_null() {
            return None;
        }
        let natural: Size = msg_send![image, size];
        let fit = (frame_width / natural.width)
            .min(frame_height / natural.height)
            .min(1.0);
        let drawn = Size {
            width: natural.width * fit,
            height: natural.height * fit,
        };
        let bounds = Rect {
            origin: Point::default(),
            size: drawn,
        };
        let allocated: *mut AnyObject = msg_send![class!(NSImageView), alloc];
        let view: *mut AnyObject = msg_send![allocated, initWithFrame: bounds];
        if view.is_null() {
            return None;
        }
        let _: () = msg_send![view, setImageScaling: 0usize];
        let _: () = msg_send![view, setImageAlignment: 0usize];
        let _: () = msg_send![view, setImage: image];
        let scale = f64::from(raster.scale);
        let wide = (drawn.width * scale).ceil() as isize;
        let high = (drawn.height * scale).ceil() as isize;
        let space = ns_string("NSDeviceRGBColorSpace");
        let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let rep: *mut AnyObject = msg_send![
            allocated,
            initWithBitmapDataPlanes: null_mut::<*mut u8>(),
            pixelsWide: wide,
            pixelsHigh: high,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: space,
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize
        ];
        if rep.is_null() {
            let _: () = msg_send![view, release];
            return None;
        }
        let _: () = msg_send![rep, setSize: drawn];
        let _: () = msg_send![view, cacheDisplayInRect: bounds, toBitmapImageRep: rep];
        let data: *const u8 = msg_send![rep, bitmapData];
        let row: isize = msg_send![rep, bytesPerRow];
        let (wide, high, row) = (wide as usize, high as usize, row as usize);
        let alpha = (!data.is_null()).then(|| {
            std::slice::from_raw_parts(data, row * high)
                .chunks_exact(row)
                .flat_map(|line| line[..wide * 4].as_chunks::<4>().0.iter().map(|p| p[3]))
                .collect::<Vec<u8>>()
        });
        let _: () = msg_send![rep, release];
        let _: () = msg_send![view, release];
        crate::symbols::ink_width(&alpha?, wide, raster.scale)
    })
}

unsafe fn draw(request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
    unsafe {
        let name = ns_string(request.name);
        if name.is_null() {
            return None;
        }
        let base: *mut AnyObject = msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: name,
            accessibilityDescription: null_mut::<AnyObject>()
        ];
        if base.is_null() {
            return None;
        }
        let config: *mut AnyObject = msg_send![
            class!(NSImageSymbolConfiguration),
            configurationWithPointSize: f64::from(request.point_size),
            weight: font_weight(request.weight)
        ];
        let image: *mut AnyObject = if config.is_null() {
            base
        } else {
            msg_send![base, imageWithSymbolConfiguration: config]
        };
        if image.is_null() {
            return None;
        }
        let glyph: Size = msg_send![image, size];
        let side = f64::from(request.box_size);
        let pixels = (side * PIXEL_SCALE).round().max(1.0) as isize;
        let space = ns_string("NSDeviceRGBColorSpace");
        let allocated: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let rep: *mut AnyObject = msg_send![
            allocated,
            initWithBitmapDataPlanes: null_mut::<*mut u8>(),
            pixelsWide: pixels,
            pixelsHigh: pixels,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: space,
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize
        ];
        if rep.is_null() {
            return None;
        }
        let _: () = msg_send![rep, setSize: Size { width: side, height: side }];
        let context: *mut AnyObject =
            msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
        if context.is_null() {
            let _: () = msg_send![rep, release];
            return None;
        }
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
        let frame = Rect {
            origin: Point {
                x: (side - glyph.width) / 2.0,
                y: (side - glyph.height) / 2.0,
            },
            size: glyph,
        };
        let _: () = msg_send![image, drawInRect: frame];
        let channel = |shift: u32| f64::from((request.rgba >> shift) & 0xff) / 255.0;
        let color: *mut AnyObject = msg_send![
            class!(NSColor),
            colorWithSRGBRed: channel(24),
            green: channel(16),
            blue: channel(8),
            alpha: channel(0)
        ];
        if !color.is_null() {
            let _: () = msg_send![color, set];
            NSRectFillUsingOperation(
                Rect {
                    origin: Point::default(),
                    size: Size {
                        width: side,
                        height: side,
                    },
                },
                COMPOSITE_SOURCE_IN,
            );
        }
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        let data: *mut AnyObject =
            msg_send![rep, representationUsingType: PNG_FILE_TYPE, properties: properties];
        let bytes = if data.is_null() {
            None
        } else {
            let length: usize = msg_send![data, length];
            let start: *const std::ffi::c_void = msg_send![data, bytes];
            (!start.is_null() && length > 0)
                .then(|| std::slice::from_raw_parts(start.cast::<u8>(), length).to_vec())
        };
        let _: () = msg_send![rep, release];
        bytes
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{image_view_ink_width, make_shared_clear_color};
    use crate::symbols::{
        fitted_symbol_mask, ink_width, symbol_image, symbol_mask, tests::request,
    };
    use ardia_ui::icon_picker::symbols::SymbolWeight;
    use ardia_ui::primitives::symbol_glyphs::SymbolRaster;
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{class, sel};

    const RACE_CASE: &str = "ARDIA_SHARED_COLOR_RACE_CASE";
    const RACES: usize = 12;

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_destructInstance(object: *mut AnyObject) -> *mut c_void;
    }

    unsafe extern "C-unwind" fn dealloc_as_chromium_does(object: *mut AnyObject, _: Sel) {
        unsafe { objc_destructInstance(object) };
    }

    #[test]
    fn shared_color_race_case() {
        if std::env::var_os(RACE_CASE).is_none() {
            return;
        }
        make_shared_clear_color();
        let hook: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) = dealloc_as_chromium_does;
        let dealloc = class!(NSObject)
            .instance_method(sel!(dealloc))
            .expect("NSObject has a dealloc");
        unsafe {
            dealloc.set_implementation(std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel),
                Imp,
            >(hook));
        }
        let ready = AtomicUsize::new(0);
        std::thread::scope(|threads| {
            for name in ["plus", "gear"] {
                let ready = &ready;
                threads.spawn(move || {
                    ready.fetch_add(1, Ordering::SeqCst);
                    while ready.load(Ordering::SeqCst) < 2 {
                        std::hint::spin_loop();
                    }
                    let raster = SymbolRaster {
                        name,
                        point_size: 13.0,
                        weight: SymbolWeight::Medium,
                        scale: 2.0,
                    };
                    assert!(symbol_mask(&raster).is_some(), "{name} draws");
                });
            }
        });
    }

    #[test]
    fn two_threads_can_draw_their_first_symbols_together_under_chromiums_dealloc() {
        for race in 0..RACES {
            let ran = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    concat!(module_path!(), "::shared_color_race_case")
                        .split_once("::")
                        .unwrap()
                        .1,
                    "--test-threads=1",
                ])
                .env(RACE_CASE, "1")
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&ran.stdout).into_owned()
                + &String::from_utf8_lossy(&ran.stderr);
            assert!(ran.status.success(), "race {race}: {} {report}", ran.status);
            assert!(report.contains("1 passed"), "race {race}: {report}");
        }
    }

    #[test]
    fn renders_system_symbols_as_png() {
        let image = symbol_image(request("house.fill")).expect("house.fill renders");
        assert!(image.bytes().starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(symbol_image(request("not.a.real.symbol.name")).is_none());
    }

    #[test]
    fn masks_render_at_the_backing_scale_and_unknown_names_refuse() {
        let raster = SymbolRaster {
            name: "chevron.left",
            point_size: 13.0,
            weight: SymbolWeight::Medium,
            scale: 2.0,
        };
        let mask = symbol_mask(&raster).expect("chevron.left renders");
        assert_eq!(mask.pixels_wide, (mask.width * 2.0).ceil() as u32);
        assert_eq!(mask.pixels_high, (mask.height * 2.0).ceil() as u32);
        assert_eq!(
            mask.alpha.len(),
            (mask.pixels_wide * mask.pixels_high) as usize
        );
        assert!(mask.alpha.contains(&255));
        let single = symbol_mask(&SymbolRaster {
            scale: 1.0,
            ..raster
        })
        .expect("1x renders");
        assert!(single.pixels_wide < mask.pixels_wide);
        assert!(
            symbol_mask(&SymbolRaster {
                name: "ardia.mark",
                ..raster
            })
            .is_none()
        );
    }

    #[test]
    fn person_pair_matches_the_old_image_view_in_plain_and_fitted_frames() {
        let raster = SymbolRaster {
            name: "person.2.fill",
            point_size: 10.0,
            weight: SymbolWeight::Semibold,
            scale: 2.0,
        };
        let natural = symbol_mask(&raster).expect("person.2.fill renders");
        let plain = ink_width(&natural.alpha, natural.pixels_wide as usize, 2.0).expect("ink");
        let plain_reference = image_view_ink_width(&raster, 64.0, 64.0).expect("reference");
        assert!(
            (plain - plain_reference).abs() <= 0.5,
            "plain {plain} vs AppKit {plain_reference}"
        );
        let fit = ardia_ui::primitives::symbol_glyphs::symbol_fit(
            natural.width,
            natural.height,
            16.0,
            10.0,
        );
        let fitted = fitted_symbol_mask(&raster, fit).expect("fitted renders");
        assert!((fitted.width - natural.width * fit).abs() < 1e-3);
        assert!((fitted.height - 10.0).abs() < 1e-3);
        let ours = ink_width(&fitted.alpha, fitted.pixels_wide as usize, 2.0).expect("ink");
        let reference = image_view_ink_width(&raster, 16.0, 10.0).expect("reference");
        assert!(
            (ours - reference).abs() <= 0.5,
            "fitted {ours} vs AppKit {reference}"
        );
        assert!((10.0..=12.0).contains(&reference), "AppKit {reference}");
    }
}
