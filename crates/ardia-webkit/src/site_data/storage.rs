use super::*;

pub async fn finish_webkit_read<F: Future<Output = Option<StorageItems>>>(
    cookies: Vec<PageCookie>,
    origins: impl IntoIterator<Item = (String, String)>,
    still: &StillWanted,
    mut read_storage: impl FnMut(String) -> F,
) -> Option<WebKitRead> {
    if !still() {
        return None;
    }
    let mut storage = BTreeMap::new();
    for (origin, root) in origins {
        let items = read_storage(root).await;
        if !still() {
            return None;
        }
        storage.insert(origin, items);
    }
    Some(WebKitRead { cookies, storage })
}

pub async fn write_webkit_storage<F: Future<Output = u64>>(
    mut result: WebKitWritten,
    storage: BTreeMap<String, StorageChange>,
    still: impl Fn() -> bool,
    mut write: impl FnMut(&str, &StorageChange) -> F,
) -> WebKitWritten {
    for (origin, change) in storage {
        if !still() {
            break;
        }
        let wanted = (change.set.len() + change.remove.len() + change.remove_if.len()) as u64;
        if wanted == 0 {
            continue;
        }
        let written = write(&origin, &change).await;
        result.storage += written;
        if written >= wanted {
            result.storage_origins.insert(origin);
        }
    }
    result
}
