use crate::tab_pictures::{PICTURE_MAX_WIDTH, PICTURE_SCALE, PictureFit};

pub(crate) fn decode_thumbnail_bgra(bytes: &[u8], fit: PictureFit) -> Option<image::RgbaImage> {
    use std::ffi::c_void;
    use std::ptr;

    use objc2_core_foundation::{CGPoint, CGRect, CGSize};

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: *const c_void;
        static kCGImageSourceCreateThumbnailWithTransform: *const c_void;
        static kCGImageSourceThumbnailMaxPixelSize: *const c_void;
        static kCGImagePropertyPixelWidth: *const c_void;
        static kCGImagePropertyPixelHeight: *const c_void;
        fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> *mut c_void;
        fn CGImageSourceCopyPropertiesAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
        fn CGImageSourceCreateThumbnailAtIndex(
            source: *const c_void,
            index: usize,
            options: *const c_void,
        ) -> *mut c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDataCreateWithBytesNoCopy(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            bytes_deallocator: *const c_void,
        ) -> *mut c_void;
        static kCFAllocatorNull: *const c_void;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFNumberCreate(
            allocator: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *mut c_void;
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void)
        -> bool;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    #[allow(clashing_extern_declarations)]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGImageGetWidth(image: *mut c_void) -> usize;
        fn CGImageGetHeight(image: *mut c_void) -> usize;
        fn CGImageRelease(image: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *mut c_void);
        fn CGContextRelease(ctx: *mut c_void);
    }

    const K_CF_NUMBER_SINT32: isize = 3;
    const K_CF_NUMBER_FLOAT64: isize = 6;
    const BGRA8_PREMULTIPLIED: u32 = 2 | (2 << 12);

    unsafe {
        let cf_data = CFDataCreateWithBytesNoCopy(
            ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            kCFAllocatorNull,
        );
        if cf_data.is_null() {
            return None;
        }
        let source = CGImageSourceCreateWithData(cf_data, ptr::null());
        CFRelease(cf_data);
        if source.is_null() {
            return None;
        }
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null());
        let mut src_w = 0.0f64;
        let mut src_h = 0.0f64;
        if !props.is_null() {
            let w_val = CFDictionaryGetValue(props, kCGImagePropertyPixelWidth);
            let h_val = CFDictionaryGetValue(props, kCGImagePropertyPixelHeight);
            if !w_val.is_null() {
                CFNumberGetValue(w_val, K_CF_NUMBER_FLOAT64, (&raw mut src_w).cast());
            }
            if !h_val.is_null() {
                CFNumberGetValue(h_val, K_CF_NUMBER_FLOAT64, (&raw mut src_h).cast());
            }
            CFRelease(props);
        }
        if src_w <= 0.0 || src_h <= 0.0 {
            CFRelease(source);
            return None;
        }
        let max_scale = match fit {
            PictureFit::Shrink => PICTURE_SCALE,
            PictureFit::Cap => 1.0,
        };
        let scale = max_scale.min(f64::from(PICTURE_MAX_WIDTH) / src_w.max(1.0));
        let target_w = ((src_w * scale).round() as u32).max(1);
        let target_h = ((src_h * scale).round() as u32).max(1);
        let max_side = target_w.max(target_h) as i32;
        let max_num = CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32,
            (&raw const max_side).cast(),
        );
        if max_num.is_null() {
            CFRelease(source);
            return None;
        }
        let keys = [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
        ];
        let vals = [kCFBooleanTrue, kCFBooleanTrue, max_num.cast()];
        let opts = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            3,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(max_num);
        if opts.is_null() {
            CFRelease(source);
            return None;
        }
        let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, opts);
        CFRelease(opts);
        CFRelease(source);
        if thumb.is_null() {
            return None;
        }
        let w = CGImageGetWidth(thumb) as u32;
        let h = CGImageGetHeight(thumb) as u32;
        if w == 0 || h == 0 {
            CGImageRelease(thumb);
            return None;
        }
        let mut pixels = vec![0u8; (w as usize).checked_mul(h as usize)?.checked_mul(4)?];
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        let ctx = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w as usize,
            h as usize,
            8,
            (w as usize) * 4,
            space,
            BGRA8_PREMULTIPLIED,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            CGImageRelease(thumb);
            return None;
        }
        CGContextDrawImage(
            ctx,
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(f64::from(w), f64::from(h)),
            ),
            thumb,
        );
        CGContextRelease(ctx);
        CGImageRelease(thumb);
        image::RgbaImage::from_raw(w, h, pixels)
    }
}
