use std::borrow::Cow;

pub fn document_key(url: &str) -> &str {
    let doc = url.split('#').next().unwrap_or(url);
    doc.strip_suffix('/').unwrap_or(doc)
}

pub fn route_of(url: &str) -> &str {
    url.find('#')
        .and_then(|at| url.get(at..))
        .filter(|fragment| fragment.starts_with("#/") || fragment.starts_with("#!/"))
        .unwrap_or("")
}

pub fn page_key(url: &str) -> String {
    format!("{}{}", document_key(url), route_of(url))
}

pub(super) fn plain_fragment(url: &str) -> &str {
    url.find('#')
        .and_then(|at| url.get(at..))
        .filter(|fragment| !fragment.starts_with("#/") && !fragment.starts_with("#!/"))
        .unwrap_or("")
}

pub fn with_root_slash(url: &str) -> String {
    match crate::url::web_origin(url) {
        Some((origin, tail)) if !tail.starts_with('/') => format!("{origin}/{tail}"),
        _ => url.to_owned(),
    }
}

pub(super) fn with_host_case<T>(
    url: &str,
    find: impl Fn(&str) -> Option<T>,
) -> Option<(Cow<'_, str>, T)> {
    if let Some(found) = find(url) {
        return Some((Cow::Borrowed(url), found));
    }
    let (origin, tail) = crate::url::web_origin(url)?;
    let (scheme, rest) = origin.split_once("://")?;
    let (user, host) = rest.split_at_checked(rest.rfind('@').map_or(0, |at| at + 1))?;
    let lower = format!(
        "{}://{user}{}{tail}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    );
    find(&lower).map(|found| (Cow::Owned(lower), found))
}
