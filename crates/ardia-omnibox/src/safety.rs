use crate::host_idn::{display_host, host_spoof_reason};
use crate::url::{PasteAction, classify, classify_paste};
use crate::{InputKind, new_tab};

pub const LONGEST_URL: usize = 32 * 1024;
pub const LONGEST_TITLE: usize = 1024;
pub const LONGEST_QUERY: usize = 2048;
pub const LONGEST_ID: usize = 128;
pub const LONGEST_PASTE: usize = 64 * 1024;
pub const LONGEST_FILE_NAME_BYTES: usize = 255;
pub const LONGEST_SHOWN_FILE_NAME: usize = 80;
const LONGEST_KEPT_EXTENSION: usize = 16;
const FALLBACK_FILE_NAME: &str = "download";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UrlSource {
    Typed,
    Pasted,
    DeepLinkSigned,
    DeepLinkUnsigned,
    DefaultBrowser,
    ShareExtension,
    ActionExtension,
    Widget,
    Intent,
    Handoff,
    Sync,
    Outbox,
    Page,
}

impl UrlSource {
    #[must_use]
    pub const fn is_from_another_app(self) -> bool {
        matches!(
            self,
            Self::DeepLinkUnsigned
                | Self::DefaultBrowser
                | Self::ShareExtension
                | Self::ActionExtension
                | Self::Intent
                | Self::Handoff
                | Self::Outbox
        )
    }

    #[must_use]
    pub const fn is_typed_by_person(self) -> bool {
        matches!(self, Self::Typed | Self::Pasted)
    }

    #[must_use]
    pub const fn longest_input(self) -> usize {
        match self {
            Self::Pasted => LONGEST_PASTE,
            _ => LONGEST_URL,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlKind {
    Web,
    Internal,
    ExternalApp { scheme: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedUrl {
    pub url: String,
    pub kind: UrlKind,
    pub from_another_app: bool,
    pub display: DisplayUrl,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlRefusal {
    Empty,
    TooLong { limit: usize },
    ControlCharacters,
    BlockedScheme { scheme: String },
    UnsupportedScheme,
    MissingHost,
    Malformed,
    InternalPageFromOutside,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayUrl {
    pub text: String,
    pub host: String,
    pub host_unicode: String,
    pub host_is_lookalike: bool,
    pub is_secure: bool,
}

const BLOCKED_TOP_LEVEL: [&str; 6] = [
    "javascript",
    "data",
    "blob",
    "file",
    "vbscript",
    "view-source",
];
const EXTERNAL_APP_SCHEMES: [&str; 8] = [
    "mailto",
    "tel",
    "telprompt",
    "sms",
    "facetime",
    "facetime-audio",
    "maps",
    "imessage",
];
const INTERNAL_SCHEMES: [&str; 2] = ["ardia", "about"];

#[must_use]
pub fn is_control(c: char) -> bool {
    c.is_control()
}

#[must_use]
pub fn is_line_separator(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

#[must_use]
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

#[must_use]
pub fn is_text_reordering(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

#[must_use]
pub fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
    )
}

#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

#[must_use]
pub fn clamp_text(text: &str, longest_utf16: usize) -> String {
    let mut used = 0usize;
    let mut end = 0usize;
    for (at, c) in text.char_indices() {
        let width = c.len_utf16();
        if used.saturating_add(width) > longest_utf16 {
            break;
        }
        used = used.saturating_add(width);
        end = at.saturating_add(c.len_utf8());
    }
    text.get(..end).unwrap_or_default().to_owned()
}

#[must_use]
pub fn flat_text(text: &str, longest_utf16: usize) -> String {
    let mut flat = String::with_capacity(text.len().min(longest_utf16.saturating_mul(3)));
    let mut used = 0usize;
    let mut in_controls = false;
    for c in text.chars().filter(|c| !is_text_reordering(*c)) {
        let breaks = is_control(c) || is_line_separator(c);
        if breaks && in_controls {
            continue;
        }
        in_controls = breaks;
        let shown = if breaks { ' ' } else { c };
        used = used.saturating_add(shown.len_utf16());
        if used > longest_utf16 {
            break;
        }
        flat.push(shown);
    }
    flat
}

#[must_use]
pub fn clean_label(text: &str, longest_utf16: usize) -> String {
    flat_text(text.trim(), longest_utf16).trim().to_owned()
}

#[must_use]
pub fn clean_title(title: &str) -> String {
    clean_label(title, LONGEST_TITLE)
}

#[must_use]
pub fn is_clean_url(url: &str) -> bool {
    url.len() <= LONGEST_URL && !url.chars().any(|c| is_control(c) || is_bidi_control(c))
}

#[must_use]
pub fn is_clean_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= LONGEST_ID
        && !id.chars().any(|c| is_control(c) || is_bidi_control(c))
}

fn scheme_and_rest(text: &str) -> Option<(String, &str)> {
    let colon = text.find(':')?;
    let scheme = text.get(..colon)?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    Some((
        scheme.to_ascii_lowercase(),
        text.get(colon.saturating_add(1)..)?,
    ))
}

fn without_tabs_and_newlines(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

pub fn validate_external_url(text: &str, source: UrlSource) -> Result<ValidatedUrl, UrlRefusal> {
    let limit = source.longest_input();
    if text.len() > limit {
        return Err(UrlRefusal::TooLong { limit });
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(UrlRefusal::Empty);
    }
    let joined = if source.is_typed_by_person() {
        without_tabs_and_newlines(trimmed)
    } else {
        trimmed.to_owned()
    };
    if joined.chars().any(|c| is_control(c) || is_bidi_control(c)) {
        return Err(UrlRefusal::ControlCharacters);
    }
    if joined.len() > LONGEST_URL {
        return Err(UrlRefusal::TooLong { limit: LONGEST_URL });
    }
    let candidate = if source.is_typed_by_person() {
        typed_candidate(&joined, source)?
    } else {
        joined
    };
    let (scheme, _) = scheme_and_rest(&candidate).ok_or(UrlRefusal::Malformed)?;
    if BLOCKED_TOP_LEVEL.contains(&scheme.as_str()) {
        return Err(UrlRefusal::BlockedScheme { scheme });
    }
    let from_another_app = source.is_from_another_app();
    if INTERNAL_SCHEMES.contains(&scheme.as_str()) {
        return internal_url(&candidate, source, from_another_app);
    }
    if EXTERNAL_APP_SCHEMES.contains(&scheme.as_str()) {
        if !source.is_typed_by_person() {
            return Err(UrlRefusal::UnsupportedScheme);
        }
        return Ok(ValidatedUrl {
            display: display_url(&candidate),
            url: candidate,
            kind: UrlKind::ExternalApp { scheme },
            from_another_app,
        });
    }
    if scheme != "http" && scheme != "https" {
        return Err(UrlRefusal::UnsupportedScheme);
    }
    let mut parsed = url::Url::parse(&candidate).map_err(|_| UrlRefusal::Malformed)?;
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(UrlRefusal::MissingHost);
    }
    if (!parsed.username().is_empty() || parsed.password().is_some())
        && (parsed.set_username("").is_err() || parsed.set_password(None).is_err())
    {
        return Err(UrlRefusal::Malformed);
    }
    let url = String::from(parsed);
    if url.len() > LONGEST_URL {
        return Err(UrlRefusal::TooLong { limit: LONGEST_URL });
    }
    Ok(ValidatedUrl {
        display: display_url(&url),
        url,
        kind: UrlKind::Web,
        from_another_app,
    })
}

fn typed_candidate(text: &str, source: UrlSource) -> Result<String, UrlRefusal> {
    if let Some((scheme, _)) = scheme_and_rest(text)
        && BLOCKED_TOP_LEVEL.contains(&scheme.as_str())
    {
        return Err(UrlRefusal::BlockedScheme { scheme });
    }
    let resolved = if source == UrlSource::Pasted {
        match classify_paste(text) {
            Some(PasteAction::Go(url)) => Some(url),
            Some(PasteAction::Search(_)) | None => None,
        }
    } else {
        match classify(text) {
            InputKind::Url(url) => Some(url),
            InputKind::Search(_) => None,
        }
    };
    resolved.ok_or(UrlRefusal::Malformed)
}

fn internal_url(
    candidate: &str,
    source: UrlSource,
    from_another_app: bool,
) -> Result<ValidatedUrl, UrlRefusal> {
    let is_blank = candidate.eq_ignore_ascii_case("about:blank");
    if !source.is_typed_by_person() && !(source == UrlSource::Page && is_blank) {
        return Err(UrlRefusal::InternalPageFromOutside);
    }
    let url = if is_blank {
        "about:blank".to_owned()
    } else if new_tab::is_new_tab_address(candidate) {
        new_tab::NEW_TAB_ADDRESS.to_owned()
    } else if candidate
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ardia://"))
    {
        crate::url::to_app_url(candidate)
    } else {
        return Err(UrlRefusal::UnsupportedScheme);
    };
    Ok(ValidatedUrl {
        display: display_url(&url),
        url,
        kind: UrlKind::Internal,
        from_another_app,
    })
}

#[must_use]
pub fn display_url(url: &str) -> DisplayUrl {
    let parsed = url::Url::parse(url).ok();
    let host = parsed
        .as_ref()
        .and_then(|p| p.host_str().map(str::to_owned))
        .unwrap_or_default();
    let host_unicode = if host.is_empty() {
        String::new()
    } else {
        display_host(&host)
    };
    let host_is_lookalike = !host.is_empty() && host_spoof_reason(&host).is_some();
    let is_secure = parsed.as_ref().is_some_and(|p| p.scheme() == "https");
    let shown = crate::url::display_url(url);
    let text = if shown
        .chars()
        .any(|c| is_bidi_control(c) || is_invisible_format(c) || is_control(c))
    {
        shown
            .chars()
            .filter(|c| !is_bidi_control(*c) && !is_invisible_format(*c) && !is_control(*c))
            .collect()
    } else {
        shown
    };
    DisplayUrl {
        text: clamp_text(&text, LONGEST_URL),
        host,
        host_unicode,
        host_is_lookalike,
        is_secure,
    }
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => {
            let ext = name.get(dot..).unwrap_or_default();
            if ext.chars().count() <= LONGEST_KEPT_EXTENSION.saturating_add(1)
                && ext.chars().skip(1).all(char::is_alphanumeric)
            {
                (name.get(..dot).unwrap_or_default(), ext)
            } else {
                (name, "")
            }
        }
        _ => (name, ""),
    }
}

fn truncate_bytes(text: &str, longest: usize) -> &str {
    if text.len() <= longest {
        return text;
    }
    let mut end = longest;
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default()
}

#[must_use]
pub fn clean_file_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '_',
            c if is_control(c) => ' ',
            c => c,
        })
        .filter(|c| !is_bidi_control(*c) && !is_invisible_format(*c))
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return FALLBACK_FILE_NAME.to_owned();
    }
    if trimmed.len() <= LONGEST_FILE_NAME_BYTES {
        return trimmed.to_owned();
    }
    let (stem, ext) = split_extension(trimmed);
    let room = LONGEST_FILE_NAME_BYTES.saturating_sub(ext.len());
    let stem = truncate_bytes(stem, room).trim_end();
    if stem.is_empty() {
        return truncate_bytes(trimmed, LONGEST_FILE_NAME_BYTES).to_owned();
    }
    format!("{stem}{ext}")
}

#[must_use]
pub fn shown_file_name(raw: &str) -> String {
    let clean = clean_file_name(raw);
    if clean.chars().count() <= LONGEST_SHOWN_FILE_NAME {
        return clean;
    }
    let (stem, ext) = split_extension(&clean);
    let keep = LONGEST_SHOWN_FILE_NAME
        .saturating_sub(ext.chars().count())
        .saturating_sub(1);
    let head: String = stem.chars().take(keep).collect();
    format!("{}\u{2026}{ext}", head.trim_end())
}

#[cfg(test)]
mod tests;
