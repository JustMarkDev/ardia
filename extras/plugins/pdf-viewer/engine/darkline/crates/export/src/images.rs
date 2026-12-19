//! Page images and embedded images, portable across native platforms and wasm32.
//!
//! No filesystem access: callers get encoded bytes and write them through their own platform I/O.

use reader_core::{CancelToken, Document, Error, ErrorKind, PixelRect, RenderRequest, Result};
use reader_ops::inspect::{ExtractMode, Inspector, PixelData};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::sync::Mutex;

/// Encoding format for a rendered page image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageImageFormat {
    Png,
    Jpeg,
    Webp,
}

impl PageImageFormat {
    /// File extension without the leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// Human-readable format name for filters and labels.
    pub fn filter_name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
        }
    }
}

fn png_error(e: png::EncodingError) -> Error {
    Error::new(ErrorKind::Render, format!("PNG: {e}"))
}

fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(png_error)?;
        writer.write_image_data(rgba).map_err(png_error)?;
        writer.finish().map_err(png_error)?;
    }
    Ok(out)
}

/// Encode straight-alpha RGBA8 pixels as PNG, JPEG or WebP.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8], format: PageImageFormat, quality: u8) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(Error::new(ErrorKind::InvalidArgument, "image dimensions must be positive"));
    }
    let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if rgba.len() != expected {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            format!("RGBA buffer has {} bytes, expected {expected} for {width}x{height}", rgba.len()),
        ));
    }
    match format {
        PageImageFormat::Png => encode_png_rgba(width, height, rgba),
        PageImageFormat::Jpeg => {
            if width > 65535 || height > 65535 {
                return Err(Error::new(ErrorKind::InvalidArgument, format!("JPEG dimensions {width}x{height} exceed 65535")));
            }
            // JPEG has no alpha: composite straight-alpha RGBA onto opaque white.
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for px in rgba.as_chunks::<4>().0 {
                let a = px[3] as u32;
                for &c in &px[..3] {
                    let v = (c as u32 * a + 255 * (255 - a) + 127) / 255;
                    rgb.push(v as u8);
                }
            }
            let mut out = Vec::new();
            let encoder = jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100));
            encoder
                .encode(&rgb, width as u16, height as u16, jpeg_encoder::ColorType::Rgb)
                .map_err(|e| Error::new(ErrorKind::Render, format!("JPEG: {e}")))?;
            Ok(out)
        }
        PageImageFormat::Webp => {
            let mut out = Vec::new();
            image_webp::WebPEncoder::new(&mut out)
                .encode(rgba, width, height, image_webp::ColorType::Rgba8)
                .map_err(|e| Error::new(ErrorKind::Render, format!("WebP: {e}")))?;
            Ok(out)
        }
    }
}

/// Render a page (or a region of it, in page points with a top-left origin) at `dpi` and encode
/// the result. Returns the encoded bytes and the pixel dimensions rendered.
pub fn render_page_image(
    doc: &Document,
    page: usize,
    dpi: f32,
    region: Option<[f32; 4]>,
    format: PageImageFormat,
    quality: u8,
    cancel: &CancelToken,
) -> Result<(Vec<u8>, u32, u32)> {
    let scale = (dpi / 72.0).max(0.1);
    let mut req = RenderRequest::page(page, scale);
    if let Some([x0, y0, x1, y1]) = region {
        let pr = PixelRect::new(
            (x0 * scale).floor().max(0.0) as u32,
            (y0 * scale).floor().max(0.0) as u32,
            ((x1 - x0) * scale).ceil().max(1.0) as u32,
            ((y1 - y0) * scale).ceil().max(1.0) as u32,
        );
        req = req.region(pr);
    }
    let bm = doc.render(&req, cancel)?;
    let bytes = encode_rgba(bm.width, bm.height, &bm.data, format, quality)?;
    Ok((bytes, bm.width, bm.height))
}

/// Bundle named byte entries into a stored (uncompressed) zip archive.
pub fn bundle_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let zip_error = |e: zip::result::ZipError| Error::new(ErrorKind::Io, e.to_string());
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        archive.start_file(name.as_str(), options).map_err(zip_error)?;
        archive.write_all(bytes)?;
    }
    Ok(archive.finish().map_err(zip_error)?.into_inner())
}

fn encode_raw_png(width: u32, height: u32, channels: u8, data: &[u8]) -> Result<Vec<u8>> {
    let color = match channels {
        1 => png::ColorType::Grayscale,
        2 => png::ColorType::GrayscaleAlpha,
        3 => png::ColorType::Rgb,
        4 => png::ColorType::Rgba,
        _ => return Err(Error::new(ErrorKind::InvalidArgument, format!("unsupported channel count {channels}"))),
    };
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(png_error)?;
        writer.write_image_data(data).map_err(png_error)?;
        writer.finish().map_err(png_error)?;
    }
    Ok(out)
}

/// Extract embedded images from selected pages, either keeping standalone stored encodings or
/// decoding everything to PNG. Returns deterministically named `(filename, bytes)` entries.
pub fn extract_embedded_images(
    insp: &Inspector,
    pages: &[usize],
    decode_to_png: bool,
    skip_small: bool,
    cancel: &CancelToken,
) -> Result<Vec<(String, Vec<u8>)>> {
    let mode = if decode_to_png { ExtractMode::Decoded } else { ExtractMode::Original };
    let already = Mutex::new(HashSet::new());
    let mut collected: Vec<(String, Vec<u8>)> = Vec::new();
    for &page in pages {
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        let drawn = insp.page_images(page, Some(mode), &already)?;
        let sizes: HashMap<&str, (u32, u32)> = drawn.images.iter().map(|i| (i.id.as_str(), (i.width, i.height))).collect();
        for (id, px) in drawn.pixels {
            if cancel.is_cancelled() {
                return Err(Error::cancelled());
            }
            if skip_small
                && let Some(&(w, h)) = sizes.get(id.as_str())
                && w.max(h) < 32
            {
                continue;
            }
            let (ext, bytes) = match px {
                PixelData::Encoded { bytes, ext } => (ext.trim_start_matches('.').to_string(), bytes),
                PixelData::Raw { width, height, channels, data } => ("png".to_string(), encode_raw_png(width, height, channels, &data)?),
            };
            collected.push((ext, bytes));
        }
    }
    let total = collected.len();
    let width = total.max(1).to_string().len().max(2);
    Ok(collected
        .into_iter()
        .enumerate()
        .map(|(i, (ext, bytes))| (format!("image-{:0width$}.{ext}", i + 1, width = width), bytes))
        .collect())
}

/// Fast count of embedded image objects on `pages`: `(image_count, pages_with_images_count)`.
pub fn count_embedded_images(insp: &Inspector, pages: &[usize], skip_small: bool) -> (usize, usize) {
    let mut image_count = 0usize;
    let mut pages_with = HashSet::new();
    for (info, on_pages) in insp.image_objects(pages) {
        if skip_small && info.width.max(info.height) < 32 {
            continue;
        }
        image_count += 1;
        for p in on_pages {
            pages_with.insert(p);
        }
    }
    (image_count, pages_with.len())
}
