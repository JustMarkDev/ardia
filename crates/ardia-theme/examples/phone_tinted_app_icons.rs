use std::fs;
use std::path::{Path, PathBuf};

use ardia_theme::ProfileColor;
use ardia_theme::winter_icon::WinterIconPalette;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::{ColorType, DynamicImage, ImageEncoder, RgbaImage, imageops};

const IOS_SIDE: u32 = 1024;
const PICTURE_SIDE: u32 = 240;
const ADAPTIVE_SIDE: u32 = 432;
const ADAPTIVE_MARK_SIDE: u32 = 260;
const IPHONE_CATALOGS: [&str; 2] = [
    "apps/phone/ios/App/Assets.xcassets",
    "apps/iphone/App/Assets.xcassets",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rasterize(svg: &str, side: u32) -> RgbaImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("the icon svg parses");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).expect("a pixmap");
    let scale = side as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    RgbaImage::from_raw(side, side, pixmap.take_demultiplied()).expect("rgba pixels")
}

fn write_png(path: &Path, image: &RgbaImage, opaque: bool) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("the folder is writable");
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
    if opaque {
        let rgb = DynamicImage::ImageRgba8(image.clone()).to_rgb8();
        encoder
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ColorType::Rgb8.into(),
            )
            .expect("png encodes");
    } else {
        encoder
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                ColorType::Rgba8.into(),
            )
            .expect("png encodes");
    }
    fs::write(path, out).expect("the png is writable");
}

fn write_webp(path: &Path, image: &RgbaImage) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("the folder is writable");
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ColorType::Rgba8.into(),
        )
        .expect("webp encodes");
    fs::write(path, out).expect("the webp is writable");
}

fn write_text(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("the folder is writable");
    fs::write(path, text).expect("the file is writable");
}

fn assert_opaque(image: &RgbaImage, id: &str) {
    assert!(
        image.pixels().all(|pixel| pixel[3] == 255),
        "{id} must be opaque so the phone can mask it"
    );
}

fn write_choice(root: &Path, color: ProfileColor, dark: bool) {
    let name = color.spec().name.to_lowercase();
    let id = if dark {
        format!("tinted-{name}-dark")
    } else {
        format!("tinted-{name}")
    };
    let resource = id.replace('-', "_");
    let palette = WinterIconPalette::from_theme(color.spec().swatch, dark);

    let square = rasterize(&palette.render_full_bleed_svg(IOS_SIDE), IOS_SIDE);
    assert_opaque(&square, &id);
    let picture = imageops::resize(
        &square,
        PICTURE_SIDE,
        PICTURE_SIDE,
        imageops::FilterType::Lanczos3,
    );

    for catalog in IPHONE_CATALOGS {
        let catalog = root.join(catalog);
        write_png(
            &catalog.join(format!("AppIcon-{id}.appiconset/icon.png")),
            &square,
            true,
        );
        write_text(
            &catalog.join(format!("AppIcon-{id}.appiconset/Contents.json")),
            r#"{"images":[{"filename":"icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}],"info":{"author":"xcode","version":1}}"#,
        );
        let preview = format!("AppIconPreview-{id}");
        write_png(
            &catalog.join(format!("{preview}.imageset/{preview}.png")),
            &picture,
            true,
        );
        write_text(
            &catalog.join(format!("{preview}.imageset/Contents.json")),
            &format!(
                r#"{{"images":[{{"filename":"{preview}.png","idiom":"universal"}}],"info":{{"author":"xcode","version":1}}}}"#
            ),
        );
    }
    write_png(
        &root.join(format!("apps/phone/assets/appIcons/{id}.png")),
        &picture,
        true,
    );

    let launcher = root.join("packages/phone/android/res-launcher");
    let plate = rasterize(&palette.render_plate_svg(ADAPTIVE_SIDE), ADAPTIVE_SIDE);
    assert_opaque(&plate, &id);
    write_webp(
        &launcher.join(format!(
            "drawable-xxxhdpi/ic_launcher_{resource}_background.webp"
        )),
        &plate,
    );
    let marks = rasterize(
        &palette.render_marks_svg(ADAPTIVE_MARK_SIDE),
        ADAPTIVE_MARK_SIDE,
    );
    let mut foreground = RgbaImage::new(ADAPTIVE_SIDE, ADAPTIVE_SIDE);
    let inset = i64::from((ADAPTIVE_SIDE - ADAPTIVE_MARK_SIDE) / 2);
    imageops::overlay(&mut foreground, &marks, inset, inset);
    write_webp(
        &launcher.join(format!(
            "drawable-xxxhdpi/ic_launcher_{resource}_foreground.webp"
        )),
        &foreground,
    );
    write_text(
        &launcher.join(format!("mipmap-anydpi-v26/ic_launcher_{resource}.xml")),
        &format!(
            "<adaptive-icon xmlns:android=\"http://schemas.android.com/apk/res/android\">\n    <background android:drawable=\"@drawable/ic_launcher_{resource}_background\" />\n    <foreground android:drawable=\"@drawable/ic_launcher_{resource}_foreground\" />\n    <monochrome android:drawable=\"@drawable/ic_launcher_monochrome\" />\n</adaptive-icon>\n"
        ),
    );
    println!("{id}");
}

fn main() {
    let root = repo_root();
    for color in ProfileColor::ALL {
        if color.spec().is_neutral() {
            continue;
        }
        for dark in [false, true] {
            write_choice(&root, color, dark);
        }
    }
}
