use std::sync::Arc;

use gpui::{Image, ImageFormat};

use super::{BoundedLru, data_uri_raster};

pub const ENCODED_DATA_URIS_KEPT: usize = 256;
pub const MAX_ENCODED_DATA_URI_BYTES: usize = 8 * 1024 * 1024;

type EncodedDataUris = parking_lot::Mutex<BoundedLru<u64, Option<Arc<Image>>>>;

fn encoded_data_uris() -> &'static EncodedDataUris {
    static ENCODED: std::sync::OnceLock<EncodedDataUris> = std::sync::OnceLock::new();
    ENCODED.get_or_init(|| {
        parking_lot::Mutex::new(BoundedLru::with_max_bytes(
            ENCODED_DATA_URIS_KEPT,
            MAX_ENCODED_DATA_URI_BYTES,
        ))
    })
}

pub(super) fn trim(aggressive: bool) -> usize {
    let keep_entries = if aggressive {
        ENCODED_DATA_URIS_KEPT / 4
    } else {
        ENCODED_DATA_URIS_KEPT / 2
    };
    let keep_bytes = if aggressive {
        MAX_ENCODED_DATA_URI_BYTES / 4
    } else {
        MAX_ENCODED_DATA_URI_BYTES / 2
    };
    encoded_data_uris()
        .lock()
        .trim_to_budget(keep_entries, keep_bytes, |_| false, |_| {})
}

pub fn encoded_data_uri(uri: &str) -> Option<Arc<Image>> {
    let key = super::data_uri::data_key(uri);
    if let Some(known) = encoded_data_uris().lock().get(&key) {
        return known.clone();
    }
    let encoded = encode_data_uri(uri);
    let bytes = std::mem::size_of::<u64>()
        + std::mem::size_of::<Option<Arc<Image>>>()
        + encoded.as_ref().map_or(0, |image| image.bytes().len());
    encoded_data_uris()
        .lock()
        .insert_sized(key, encoded.clone(), bytes);
    encoded
}

pub enum PreparedImage<T> {
    Pending,
    Unreadable,
    Ready(T),
}

impl<T> PreparedImage<T> {
    pub fn known(image: Option<T>) -> Self {
        image.map_or(PreparedImage::Unreadable, PreparedImage::Ready)
    }
}

pub fn prepared_data_uri(uri: &str) -> PreparedImage<Arc<Image>> {
    let key = super::data_uri::data_key(uri);
    match encoded_data_uris().lock().get(&key) {
        Some(known) => PreparedImage::known(known.clone()),
        None => PreparedImage::Pending,
    }
}

fn encode_data_uri(uri: &str) -> Option<Arc<Image>> {
    let raster = data_uri_raster(uri)?;
    let mut png = std::io::Cursor::new(Vec::new());
    raster.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let image = Image::from_bytes(ImageFormat::Png, png.into_inner());
    Some(Arc::new(image))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    #[test]
    fn an_inline_icon_is_encoded_once_and_shared_after() {
        let first = encoded_data_uri(DOT).expect("encoded");
        let again = encoded_data_uri(DOT).expect("encoded again");
        assert!(
            Arc::ptr_eq(&first, &again),
            "a toolbar rebuild reuses the icon it already encoded"
        );
        assert_eq!(first.id(), again.id());
        assert!(encoded_data_uri("data:image/png;base64,@@@").is_none());
        assert!(encoded_data_uri("data:image/png;base64,@@@").is_none());
    }
}
