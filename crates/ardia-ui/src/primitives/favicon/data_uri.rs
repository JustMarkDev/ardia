use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use futures::StreamExt as _;
use gpui::RenderImage;

use super::{
    BoundedLru, MAX_CACHED, MAX_DATA_URI, MAX_DECODED_BYTES, data_uri_raster, favicon_from_rgba,
};

thread_local! {
    pub(super) static DECODED: RefCell<BoundedLru<u64, Option<DataIcon>>> =
        RefCell::new(BoundedLru::with_max_bytes(MAX_CACHED, MAX_DECODED_BYTES));
}

pub(super) struct DataIcon {
    image: Arc<RenderImage>,
    theme: ardia_theme::IconTheme,
}

fn decode_icon(uri: &str) -> Option<DataIcon> {
    let raster = data_uri_raster(uri)?;
    let theme = ardia_theme::classify_icon(ardia_theme::IconPixels {
        width: raster.width() as usize,
        height: raster.height() as usize,
        rgba: raster.as_raw(),
    });
    Some(DataIcon {
        image: favicon_from_rgba(raster),
        theme,
    })
}

pub fn decode_data_uri(uri: &str) -> Option<Arc<RenderImage>> {
    decode_icon(uri).map(|icon| icon.image)
}

pub(super) fn data_key(uri: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    uri.hash(&mut hasher);
    hasher.finish()
}

const MAX_PENDING: usize = 128;
type DecodeJob = ardia_telemetry::counted::Counted<(u64, String)>;

struct Decoder {
    jobs: futures::channel::mpsc::Sender<DecodeJob>,
    pending: HashSet<u64>,
}

thread_local! {
    static DECODER: RefCell<Option<Decoder>> = const { RefCell::new(None) };
}

fn remember_data_icon(key: u64, decoded: Option<DataIcon>) {
    let bytes = std::mem::size_of::<u64>()
        + std::mem::size_of::<Option<DataIcon>>()
        + decoded
            .as_ref()
            .and_then(|icon| icon.image.as_bytes(0))
            .map_or(0, <[u8]>::len);
    DECODED.with_borrow_mut(|cache| cache.insert_sized(key, decoded, bytes));
}

pub fn start_data_uri_decoder(
    cx: &mut gpui::App,
    ready: impl Fn(&str, ardia_theme::IconTheme) + 'static,
) {
    let (jobs, inbox) = futures::channel::mpsc::channel::<DecodeJob>(MAX_PENDING);
    DECODER.replace(Some(Decoder {
        jobs,
        pending: HashSet::new(),
    }));
    cx.spawn(async move |cx| {
        let mut batches = inbox.ready_chunks(16);
        while let Some(batch) = batches.next().await {
            let results = cx
                .background_executor()
                .spawn_with_priority(gpui::Priority::Low, async move {
                    batch
                        .into_iter()
                        .map(|job| {
                            job.run(|(key, uri)| {
                                let icon = decode_icon(&uri);
                                (key, uri, icon)
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            for (key, uri, icon) in results {
                DECODER.with_borrow_mut(|decoder| {
                    if let Some(decoder) = decoder {
                        decoder.pending.remove(&key);
                    }
                });
                let theme = icon.as_ref().map(|icon| icon.theme);
                remember_data_icon(key, icon);
                if let Some(theme) = theme {
                    ready(&uri, theme);
                }
            }
            cx.refresh();
        }
    })
    .detach();
}

pub(super) fn trim(aggressive: bool) -> usize {
    let keep_entries = if aggressive {
        MAX_CACHED / 4
    } else {
        MAX_CACHED / 2
    };
    let keep_bytes = if aggressive {
        MAX_DECODED_BYTES / 4
    } else {
        MAX_DECODED_BYTES / 2
    };
    DECODED
        .with_borrow_mut(|cache| cache.trim_to_budget(keep_entries, keep_bytes, |_| false, |_| {}))
}

pub fn prime_data_uri(uri: &str) {
    remember_data_icon(data_key(uri), decode_icon(uri));
}

pub fn cached_data_theme(uri: &str) -> Option<ardia_theme::IconTheme> {
    DECODED.with_borrow_mut(|cache| Some(cache.get(&data_key(uri))?.as_ref()?.theme))
}

pub fn cached_data_uri(uri: &str) -> Option<Arc<RenderImage>> {
    lookup(uri).flatten()
}

pub(super) fn lookup(uri: &str) -> Option<Option<Arc<RenderImage>>> {
    if uri.len() > MAX_DATA_URI {
        return Some(None);
    }
    let key = data_key(uri);
    if let Some(hit) = DECODED.with_borrow_mut(|cache| {
        cache
            .get(&key)
            .map(|found| found.as_ref().map(|icon| Arc::clone(&icon.image)))
    }) {
        return Some(hit);
    }
    DECODER.with_borrow_mut(|decoder| {
        let Some(decoder) = decoder else { return };
        if decoder.pending.len() < MAX_PENDING
            && !decoder.pending.contains(&key)
            && decoder
                .jobs
                .try_send(DecodeJob::new((key, uri.to_owned())))
                .is_ok()
        {
            decoder.pending.insert(key);
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::super::{Favicon, tab_favicon_of};
    use super::*;
    use ardia_state::ProfileId;
    use std::cell::Cell;

    #[gpui::test]
    fn inline_icons_replace_the_first_frame_fallback_and_deduplicate(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut tab = ardia_state::tabs::Tab::new(
            ardia_state::TabId::from("async-icon"),
            ardia_state::WindowId::from("win-1"),
            ProfileId::default_profile(),
            "https://example.com/",
            0,
        );
        let uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><circle cx='8' cy='8' r='7' fill='red'/></svg>".to_owned();
        tab.favicon = Some(uri.clone());
        let seen = std::rc::Rc::new(Cell::new(0));
        let count = seen.clone();
        cx.update(|cx| start_data_uri_decoder(cx, move |_, _| count.set(count.get() + 1)));
        assert_eq!(tab_favicon_of(&tab), Favicon::Letter('E'));
        assert_eq!(tab_favicon_of(&tab), Favicon::Letter('E'));
        assert!(cached_data_uri("data:image/png;base64,broken").is_none());
        assert_eq!(seen.get(), 0);
        cx.run_until_parked();
        assert_eq!(seen.get(), 1);
        let Favicon::Image(icon) = tab_favicon_of(&tab) else {
            panic!("missing icon")
        };
        assert!(Arc::ptr_eq(&icon, &cached_data_uri(&uri).unwrap()));
        assert!(cached_data_uri("data:image/png;base64,broken").is_none());
        DECODER.with_borrow(|decoder| assert!(decoder.as_ref().unwrap().pending.is_empty()));
    }
}
