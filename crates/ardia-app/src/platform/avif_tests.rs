use crate::favicons::{ICON_RASTER_SIDE, prepare};
use crate::media_artwork::decode_artwork;

const AVIF: &[u8] = include_bytes!("../../tests/fixtures/artwork-16x9.avif");

#[test]
fn an_avif_icon_decodes_like_the_engine_accepts_it() {
    let entry = prepare(AVIF).expect("the engine hands AVIF icons over, so they must decode");
    let size = entry.image.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    assert_eq!(width, ICON_RASTER_SIDE);
    assert!(height < width);
}

#[test]
fn avif_artwork_like_youtubes_thumbnails_decodes() {
    let image = decode_artwork(AVIF).expect("YouTube serves its hqdefault.jpg art as AVIF");
    let decoded = image::load_from_memory(&image.bytes).expect("a png");
    let (width, height) = (decoded.width(), decoded.height());
    assert!(width > height, "{width}x{height}");
}
