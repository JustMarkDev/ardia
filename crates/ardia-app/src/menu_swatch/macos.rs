#[path = "../menu_swatch.rs"]
mod shared;
pub use shared::*;

pub fn image(rgb: u32) -> Option<objc2::rc::Retained<objc2_app_kit::NSImage>> {
    use objc2::AllocAnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSSize;
    let pixels = crate::native_ui::platform::premultiplied_image(pixels(rgb))?;
    let size = NSSize::new(SWATCH_POINTS, SWATCH_POINTS);
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &pixels,
        size,
    ))
}
