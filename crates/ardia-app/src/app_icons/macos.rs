use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSRunningApplication, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSSize, NSString};

pub(super) fn app_path(bundle: &str) -> Option<String> {
    let url = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle))?;
    Some(url.path()?.to_string())
}

fn png(icon: &NSImage, points: f64) -> Option<Vec<u8>> {
    icon.setSize(NSSize::new(points * 2.0, points * 2.0));
    let tiff = icon.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}

pub(super) fn running_icon(pid: i32, points: f64) -> Option<Vec<u8>> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    let icon = app.icon()?;
    png(&icon, points)
}
