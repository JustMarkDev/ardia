use ardia_state::BrowserState;
use serde_json::{Value, json};

use super::super::{PluginCtx, STOPPED, fs, net::document, text_arg};
use super::{MAX_URL_BYTES, window_visible};

fn document_url(ctx: &PluginCtx, args: &[Value]) -> Result<url::Url, String> {
    let id = text_arg(args, 0, "tabId")?;
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err("invalid tabId".into());
    }
    let state = ctx.env.state().ok_or(STOPPED)?;
    visible_document_url(&state, &id, ctx.effective.private_windows)
}

fn visible_document_url(
    state: &BrowserState,
    id: &str,
    private_windows: bool,
) -> Result<url::Url, String> {
    let tab = state
        .tab(id)
        .filter(|tab| {
            window_visible(state, &tab.window_id, private_windows)
                && (private_windows || !tab.profile_id.is_incognito())
        })
        .ok_or("there's no visible tab with that id")?;
    if tab.url.len() > MAX_URL_BYTES || tab.url.chars().any(char::is_control) {
        return Err("invalid document URL".into());
    }
    url::Url::parse(&tab.url).map_err(|_| "invalid document URL".into())
}

fn mime_hint(url: &url::Url) -> Option<&'static str> {
    let path = url.to_file_path().ok();
    let name = path
        .as_deref()
        .and_then(std::path::Path::to_str)
        .unwrap_or(url.path());
    if url.query_pairs().any(|(key, value)| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "file" | "filename" | "download" | "format" | "type" | "mime" | "response-content-type"
        ) && (value.eq_ignore_ascii_case("pdf")
            || value.eq_ignore_ascii_case("application/pdf")
            || value.to_ascii_lowercase().ends_with(".pdf"))
    }) {
        return Some("application/pdf");
    }
    match std::path::Path::new(name)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => Some("application/pdf"),
        "epub" => Some("application/epub+zip"),
        "html" | "htm" => Some("text/html"),
        "txt" => Some("text/plain"),
        "svg" => Some("image/svg+xml"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        _ => None,
    }
}

pub(super) fn content_type(ctx: &PluginCtx, args: &[Value]) -> Result<Value, String> {
    let url = document_url(ctx, args)?;
    let mut mime = mime_hint(&url).map(str::to_owned);
    if mime.is_none()
        && matches!(url.scheme(), "http" | "https")
        && let Ok(response) = document::retrieve(ctx, url.as_str(), None)
        && response.status.is_success()
    {
        mime = response.mime_type();
    }
    Ok(json!({"url":url.as_str(), "mimeType":mime}))
}

pub(super) fn save_document(ctx: &PluginCtx, args: &[Value]) -> Result<Value, String> {
    let url = document_url(ctx, args)?;
    let dest = text_arg(args, 1, "destPath")?;
    match url.scheme() {
        "file" => {
            let local = url.to_file_path().map_err(|_| "invalid local file URL")?;
            let raw = local
                .to_str()
                .filter(|s| s.len() <= 4096 && !s.contains('\0'))
                .ok_or("invalid local path")?;
            ctx.audit.record("fs", &format!("read {raw}"));
            let (file, mut bytes) = fs::regular_file(&local)?;
            let path = if dest.is_empty() {
                local.clone()
            } else {
                fs::resolve(ctx, &dest)?
            };
            if path != local {
                if bytes > document::MAX_BYTES {
                    return Err("the document exceeds 256 MiB".into());
                }
                ctx.audit.record("fs", &format!("write {}", path.display()));
                bytes = document::copy(ctx, file, &path)?;
            }
            Ok(json!({"path":path, "source":"file", "mimeType":mime_hint(&url), "bytes":bytes}))
        }
        "http" | "https" => {
            let path = fs::resolve(ctx, &dest)?;
            let response = document::retrieve(ctx, url.as_str(), Some(&path))?;
            if !response.status.is_success() {
                return Err(format!(
                    "document download returned HTTP {}",
                    response.status
                ));
            }
            let mime = response
                .mime_type()
                .or_else(|| mime_hint(&url).map(str::to_owned));
            Ok(json!({"path":path, "source":"network", "mimeType":mime, "bytes":response.bytes}))
        }
        _ => Err("only local files and HTTP(S) documents can be saved".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::ProfileId;
    use ardia_state::windows::WindowKind;

    #[test]
    fn document_lookup_checks_the_private_grant_before_exposing_a_url() {
        use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};
        let profile = ProfileId::default_profile();
        let store = profile_store("viewer", &profile);
        open_window(&store, WindowKind::Main, Some(profile));
        let window = open_window(&store, WindowKind::Incognito, None);
        let url = "https://example.org/download?filename=paper.PDF";
        let tab = open_tab(&store, window, url);
        let snapshot = store.snapshot();
        assert!(visible_document_url(&snapshot, tab.as_str(), false).is_err());
        let granted = visible_document_url(&snapshot, tab.as_str(), true).unwrap();
        assert_eq!(granted.as_str(), url);
        assert_eq!(mime_hint(&granted), Some("application/pdf"));
    }
}
