use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::fs;
use super::{
    DEFAULT_TIMEOUT, Handle, MAX_TIMEOUT, PluginCtx, STOPPED, checked_url, connections,
    fetch::describe, header_list, text_arg,
};

pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

struct PendingFile {
    file: File,
    temporary: TemporaryPath,
}

struct TemporaryPath(PathBuf);

impl Drop for TemporaryPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl PendingFile {
    fn new(path: &Path) -> Result<Self, String> {
        let parent = path.parent().ok_or("a file needs a parent directory")?;
        let temporary = parent.join(format!(".ardia-{}.tmp", uuid::Uuid::new_v4()));
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&temporary).map_err(|e| e.to_string())?;
        Ok(Self {
            file,
            temporary: TemporaryPath(temporary),
        })
    }

    fn commit(self, ctx: &PluginCtx, path: &Path) -> Result<(), String> {
        drop(self.file);
        if !ctx.alive() {
            return Err(STOPPED.into());
        }
        std::fs::rename(&self.temporary.0, path).map_err(|e| e.to_string())
    }
}

pub fn copy(ctx: &PluginCtx, file: File, path: &Path) -> Result<u64, String> {
    use std::io::Read as _;
    let mut pending = PendingFile::new(path)?;
    let bytes = std::io::copy(&mut file.take(MAX_BYTES + 1), &mut pending.file)
        .map_err(|e| e.to_string())?;
    if bytes > MAX_BYTES {
        return Err("the document exceeds 256 MiB".into());
    }
    pending.commit(ctx, path)?;
    Ok(bytes)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    method: Option<String>,
    headers: Option<Value>,
    timeout_ms: Option<u64>,
    max_bytes: Option<u64>,
}

pub fn fetch_to_file(ctx: &PluginCtx, args: &[Value]) -> Result<Value, String> {
    let url = text_arg(args, 0, "url")?;
    let path = fs::resolve(ctx, &text_arg(args, 1, "path")?)?;
    if args.get(2).is_some_and(|value| !value.is_object()) {
        return Err("options must be an object".into());
    }
    let opts: Options = serde_json::from_value(args.get(2).cloned().unwrap_or_else(|| json!({})))
        .map_err(|e| e.to_string())?;
    let method = opts
        .method
        .unwrap_or_else(|| "GET".into())
        .to_ascii_uppercase();
    if method.is_empty() || method.len() > 16 || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("invalid HTTP method".into());
    }
    let headers = header_list(opts.headers.as_ref())?;
    let limit = opts.max_bytes.unwrap_or(MAX_BYTES).min(MAX_BYTES);
    let timeout = opts
        .timeout_ms
        .map(Duration::from_millis)
        .unwrap_or(DEFAULT_TIMEOUT)
        .min(MAX_TIMEOUT);
    if limit == 0 || timeout.is_zero() {
        return Err("maxBytes and timeoutMs must be positive".into());
    }
    let response = request(ctx, &url, Some(&path), &method, headers, timeout, limit)?;
    Ok(json!({
        "status": response.status.as_u16(),
        "contentType": response.content_type,
        "bytes": response.bytes,
        "path": path,
        "finalUrl": response.final_url,
    }))
}

pub struct Download {
    pub status: reqwest::StatusCode,
    pub bytes: u64,
    content_type: Option<String>,
    final_url: String,
}

impl Download {
    pub fn mime_type(&self) -> Option<String> {
        let mime = self.content_type.as_deref()?.split(';').next()?.trim();
        mime.contains('/').then(|| mime.to_ascii_lowercase())
    }
}

pub fn retrieve(ctx: &PluginCtx, url: &str, path: Option<&Path>) -> Result<Download, String> {
    let (method, timeout) = if path.is_some() {
        ("GET", DEFAULT_TIMEOUT)
    } else {
        ("HEAD", Duration::from_secs(2))
    };
    request(ctx, url, path, method, Vec::new(), timeout, MAX_BYTES)
}

fn request(
    ctx: &PluginCtx,
    raw: &str,
    path: Option<&Path>,
    method: &str,
    headers: Vec<(String, String)>,
    timeout: Duration,
    limit: u64,
) -> Result<Download, String> {
    if raw.len() > super::super::browser::MAX_URL_BYTES || raw.chars().any(char::is_control) {
        return Err("invalid document URL".into());
    }
    let url = checked_url(raw, &["http", "https"])?;
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .build()
        .map_err(|e| describe(&e))?;
    ctx.audit.record("net", &format!("{method} {url}"));
    let mut request = client.request(method, url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let open = connections(ctx);
    let (abort, canceled) = futures::channel::oneshot::channel();
    let id = open.add(Handle::Fetch(abort))?;
    let result = runtime.block_on(async {
        let work = async {
            if !ctx.alive() {
                return Err(STOPPED.into());
            }
            let mut response = request.send().await.map_err(|e| describe(&e))?;
            let status = response.status();
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|h| h.to_str().ok())
                .filter(|s| s.len() <= 1024)
                .map(str::to_owned);
            let mut bytes = 0u64;
            if let Some(path) = path.filter(|_| status.is_success()) {
                if response.content_length().is_some_and(|n| n > limit) {
                    return Err("the document exceeds maxBytes".into());
                }
                ctx.audit.record("fs", &format!("write {}", path.display()));
                let mut pending = PendingFile::new(path)?;
                while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
                    bytes += chunk.len() as u64;
                    if bytes > limit {
                        return Err("the document exceeds maxBytes".into());
                    }
                    pending.file.write_all(&chunk).map_err(|e| e.to_string())?;
                }
                pending.commit(ctx, path)?;
            }
            Ok(Download {
                status,
                content_type,
                bytes,
                final_url: response.url().to_string(),
            })
        };
        match futures::future::select(canceled, Box::pin(work)).await {
            futures::future::Either::Left(_) => Err(STOPPED.into()),
            futures::future::Either::Right((result, _)) => result,
        }
    });
    open.remove(id);
    result
}
