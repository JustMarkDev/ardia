//! Sending a form: what a `SubmitForm` action or `this.submitForm` would send, and the safe way to
//! send it. Pure data and checks for every platform (the payload, the dialog's words, the refusal);
//! the network itself is native only, and the browser build hands the same prepared request to
//! `fetch`.
//!
//! A submit is a request a document makes to a server with the form's values, so the rules are the
//! strictest in the app: only a person's click starts one, only a public `https://` host receives
//! one (never a plain `http://` address, a local or private one, or another scheme, on the first
//! request or any redirect), every send is confirmed with the whole destination and the fields,
//! the response body is never read, and sending is not saving: nothing here touches the document's
//! edits, undo history, journal or clean state.

use crate::edit::EditDoc;
use crate::edit::SaveOptions;
use crate::edit::forms::{Kind, Value, fields};
use reader_core::url::{SubmitUrlError, check_submit_url};
use std::fmt::Write as _;

/// ISO 32000-1 Table 237's `/F` flags this reads.
const INCLUDE: u32 = 1 << 0;
const INCLUDE_NO_VALUE: u32 = 1 << 1;
const EXPORT_FORMAT: u32 = 1 << 2;
const GET_METHOD: u32 = 1 << 3;
const XFDF: u32 = 1 << 5;
const SUBMIT_PDF: u32 = 1 << 8;

/// The most redirects a send follows (and then gives up).
pub const MAX_REDIRECTS: usize = 3;

/// What a submit carries: HTML form fields in a URL or body, an FDF or XFDF data set, or the whole
/// document as a PDF (ISO 32000-1 Table 237: SubmitPDF, then XFDF, then ExportFormat and
/// GetMethod, then FDF).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SubmitFormat {
    HtmlPost,
    HtmlGet,
    Fdf,
    Xfdf,
    Pdf,
}

impl SubmitFormat {
    pub fn from_flags(flags: u32) -> SubmitFormat {
        if flags & SUBMIT_PDF != 0 {
            SubmitFormat::Pdf
        } else if flags & XFDF != 0 {
            SubmitFormat::Xfdf
        } else if flags & EXPORT_FORMAT != 0 {
            if flags & GET_METHOD != 0 {
                SubmitFormat::HtmlGet
            } else {
                SubmitFormat::HtmlPost
            }
        } else {
            SubmitFormat::Fdf
        }
    }

    /// The three letters the C interface's JSON uses.
    pub fn wire(self) -> &'static str {
        match self {
            SubmitFormat::HtmlPost | SubmitFormat::HtmlGet => "html",
            SubmitFormat::Fdf => "fdf",
            SubmitFormat::Xfdf => "xfdf",
            SubmitFormat::Pdf => "pdf",
        }
    }
}

/// Why a submit never reached the network. A refusal is said in a quiet pill, never a dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitRefusal {
    /// No click asked for it (a page opening or closing, a timer, focus, hover or a blur).
    Automatic { host: String },
    /// Plain `http://`, or a redirect that downgrades to it.
    Unencrypted { host: String },
    /// A loopback, private, link-local or `.local` destination (literal or resolved).
    PrivateAddress { host: String },
    /// Anything but a web address: `mailto:`, `file:`, `javascript:`, a malformed URL.
    UnsupportedScheme,
}

impl SubmitRefusal {
    /// The host to name in the pill, when there is one.
    pub fn host(&self) -> Option<&str> {
        match self {
            SubmitRefusal::Automatic { host }
            | SubmitRefusal::Unencrypted { host }
            | SubmitRefusal::PrivateAddress { host } => Some(host),
            SubmitRefusal::UnsupportedScheme => None,
        }
    }
}

/// A submit ready for the person to confirm: every value it would send, already serialized.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedSubmit {
    /// The address the request goes to (for a GET, with the encoded fields in its query).
    pub url: String,
    /// The address as the dialog shows it in full.
    pub display_url: String,
    /// The host the dialog's title names.
    pub host: String,
    pub format: SubmitFormat,
    /// "POST" or "GET".
    pub method: &'static str,
    pub content_type: Option<&'static str>,
    /// Empty for a GET (the fields are in the URL).
    pub body: Vec<u8>,
    /// The whole document is sent (SubmitPDF), not a field set.
    pub whole_document: bool,
    /// The fields to show, in document order: name and value as the payload carries them.
    pub fields: Vec<(String, String)>,
}

/// What a submit asks the window to do: refuse it quietly, or ask the person first.
#[derive(Clone, Debug, PartialEq)]
pub enum SubmitDecision {
    Refused(SubmitRefusal),
    Confirm(PreparedSubmit),
}

/// What sending did. The response body is never read; only the status and whether a connection
/// was made at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitOutcome {
    Sent {
        host: String,
        status: u16,
    },
    HttpError {
        host: String,
        status: u16,
    },
    Unencrypted {
        host: String,
    },
    PrivateAddress {
        host: String,
    },
    NetworkError {
        host: String,
    },
    /// The browser's `fetch` was refused by the site's CORS policy: whether the form arrived
    /// cannot be known.
    BrowserBlocked {
        host: String,
    },
}

impl SubmitOutcome {
    pub fn host(&self) -> &str {
        match self {
            SubmitOutcome::Sent { host, .. }
            | SubmitOutcome::HttpError { host, .. }
            | SubmitOutcome::Unencrypted { host }
            | SubmitOutcome::PrivateAddress { host }
            | SubmitOutcome::NetworkError { host }
            | SubmitOutcome::BrowserBlocked { host } => host,
        }
    }
}

/// Prepare the form for `url`: refuse a destination that must never be sent to (or one no click
/// asked for), else serialize the fields in the format `flags` names.
///
/// Reads the document only: no appearance is regenerated, no undo step made, no journal written.
pub fn prepare_submit(
    doc: &EditDoc,
    url: &str,
    filter_fields: &[String],
    flags: u32,
    user_initiated: bool,
) -> Result<SubmitDecision, String> {
    let checked = check_submit_url(url);
    if !user_initiated {
        // A destination refusal names its own reason even when nothing clicked; a valid public
        // host is the automatic refusal.
        return Ok(SubmitDecision::Refused(match checked {
            Ok(host) => SubmitRefusal::Automatic { host },
            Err(SubmitUrlError::Unencrypted { host }) => SubmitRefusal::Unencrypted { host },
            Err(SubmitUrlError::PrivateAddress { host }) => SubmitRefusal::PrivateAddress { host },
            Err(SubmitUrlError::UnsupportedScheme) => SubmitRefusal::UnsupportedScheme,
        }));
    }
    let host = match checked {
        Ok(host) => host,
        Err(SubmitUrlError::Unencrypted { host }) => {
            return Ok(SubmitDecision::Refused(SubmitRefusal::Unencrypted { host }));
        }
        Err(SubmitUrlError::PrivateAddress { host }) => {
            return Ok(SubmitDecision::Refused(SubmitRefusal::PrivateAddress {
                host,
            }));
        }
        Err(SubmitUrlError::UnsupportedScheme) => {
            return Ok(SubmitDecision::Refused(SubmitRefusal::UnsupportedScheme));
        }
    };
    let format = SubmitFormat::from_flags(flags);
    let mut prepared = PreparedSubmit {
        url: url.to_string(),
        display_url: reader_core::url::display_full(url),
        host,
        format,
        method: "POST",
        content_type: None,
        body: Vec::new(),
        whole_document: false,
        fields: Vec::new(),
    };
    match format {
        SubmitFormat::Pdf => {
            prepared.body = doc
                .to_bytes(&SaveOptions::default())
                .map_err(|e| format!("the document couldn't be written: {e}"))?;
            prepared.content_type = Some("application/pdf");
            prepared.whole_document = true;
        }
        SubmitFormat::HtmlPost | SubmitFormat::HtmlGet => {
            let values = selected_fields(doc, filter_fields, flags);
            let encoded = form_encode(&values);
            prepared.fields = values;
            prepared.content_type = Some("application/x-www-form-urlencoded");
            if format == SubmitFormat::HtmlGet {
                prepared.method = "GET";
                prepared.url = append_query(url, &encoded);
                prepared.display_url = reader_core::url::display_full(&prepared.url);
                prepared.content_type = None;
            } else {
                prepared.body = encoded.into_bytes();
            }
        }
        SubmitFormat::Fdf => {
            let values = selected_fields(doc, filter_fields, flags);
            prepared.body = fdf(&values).into_bytes();
            prepared.fields = values;
            prepared.content_type = Some("application/vnd.fdf");
        }
        SubmitFormat::Xfdf => {
            let values = selected_fields(doc, filter_fields, flags);
            prepared.body = xfdf(&values).into_bytes();
            prepared.fields = values;
            prepared.content_type = Some("application/vnd.adobe.xfdf");
        }
    }
    Ok(SubmitDecision::Confirm(prepared))
}

/// The fields a submit sends: exportable terminal fields, narrowed by the action's `/Fields` (an
/// include list, or an exclude list without the Include flag), with a value unless
/// IncludeNoValueFields asks for empty ones too.
fn selected_fields(doc: &EditDoc, filter_fields: &[String], flags: u32) -> Vec<(String, String)> {
    let include = flags & INCLUDE != 0;
    let include_no_value = flags & INCLUDE_NO_VALUE != 0;
    let mut out = Vec::new();
    for f in fields(doc) {
        if matches!(f.kind, Kind::PushButton | Kind::Signature | Kind::Unknown) || f.no_export {
            continue;
        }
        let named = filter_fields.contains(&f.name);
        if (include && !named) || (!include && named) {
            continue;
        }
        let has_value = match &f.value {
            Value::Text(v) => !v.is_empty(),
            Value::Choice(v) => !v.is_empty(),
            Value::On(v) => v.is_some(),
        };
        if !has_value && !include_no_value {
            continue;
        }
        match &f.value {
            Value::Text(v) => out.push((f.name, v.clone())),
            Value::Choice(chosen) => out.extend(chosen.iter().map(|c| (f.name.clone(), c.clone()))),
            // A check box or radio button that is off has no value to send; its on-state name is
            // what a form would carry.
            Value::On(Some(state)) => out.push((f.name, state.clone())),
            Value::On(None) => {}
        }
    }
    out
}

/// `name=value&…` with the HTML form's percent-encoding: spaces as `+`, every byte outside the
/// unreserved set as `%XX`.
fn form_encode(values: &[(String, String)]) -> String {
    let mut out = String::new();
    for (i, (name, value)) in values.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        escape_form(&mut out, name);
        out.push('=');
        escape_form(&mut out, value);
    }
    out
}

fn escape_form(out: &mut String, s: &str) {
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
}

/// `url` with the form's parameters appended: its existing query kept, before any fragment.
fn append_query(url: &str, params: &str) -> String {
    if params.is_empty() {
        return url.to_string();
    }
    let (before_fragment, fragment) = match url.find('#') {
        Some(at) => (&url[..at], &url[at..]),
        None => (url, ""),
    };
    let separator = if before_fragment.contains('?') {
        if before_fragment.ends_with('?') || before_fragment.ends_with('&') {
            ""
        } else {
            "&"
        }
    } else {
        "?"
    };
    format!("{before_fragment}{separator}{params}{fragment}")
}

/// A PDF string literal, or UTF-16BE hexadecimal for text that isn't ASCII (PDFDocEncoding is
/// close enough for the ASCII a field name or a check box's state uses).
fn pdf_string(s: &str) -> String {
    if s.is_ascii() {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('(');
        for c in s.chars() {
            match c {
                '(' | ')' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
        out.push(')');
        out
    } else {
        let mut out = String::from("<FEFF");
        for unit in s.encode_utf16() {
            let _ = write!(out, "{unit:04X}");
        }
        out.push('>');
        out
    }
}

/// A PDF FDF data set: one `/FDF /Fields` entry per field and value.
fn fdf(values: &[(String, String)]) -> String {
    let mut body = String::from("%FDF-1.2\n1 0 obj\n<< /FDF << /Fields [");
    for (name, value) in values {
        let _ = write!(
            body,
            " << /T {} /V {} >>",
            pdf_string(name),
            pdf_string(value)
        );
    }
    body.push_str(" ] >> >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n");
    body
}

fn xml_escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {
                let _ = write!(out, "&#x{:X};", c as u32);
            }
            c => out.push(c),
        }
    }
}

/// An XFDF data set: UTF-8, XML-escaped, one `<field>` per name and value.
fn xfdf(values: &[(String, String)]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\n<fields>\n",
    );
    for (name, value) in values {
        out.push_str("<field name=\"");
        xml_escape(&mut out, name);
        out.push_str("\"><value>");
        xml_escape(&mut out, value);
        out.push_str("</value></field>\n");
    }
    out.push_str("</fields>\n</xfdf>\n");
    out
}

// ---- The network, native only ----

/// One request the loop below sends. The transport connects; it never decides whether a
/// destination may be reached (the loop and its resolver do).
#[cfg(not(target_arch = "wasm32"))]
pub struct SubmitRequest<'a> {
    pub url: &'a str,
    pub method: &'a str,
    pub body: &'a [u8],
    pub content_type: Option<&'a str>,
}

/// A response header: the status and, for a redirect, its `Location`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitResponse {
    pub status: u16,
    pub location: Option<String>,
}

/// Why a transport made no connection. A private address is named so the loop can say which.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    PrivateAddress { host: String },
    Network,
}

/// Sends one request. [`UreqTransport`] is the real one; tests give a scripted one so a redirect
/// chain, a status and a DNS rebinding are exercised without a network.
#[cfg(not(target_arch = "wasm32"))]
pub trait SubmitTransport: Send + Sync {
    fn send(&self, request: &SubmitRequest<'_>) -> Result<SubmitResponse, TransportError>;
}

/// The names a send resolves: the system's resolver in the app, a scripted one in tests.
#[cfg(not(target_arch = "wasm32"))]
pub trait SubmitLookup: Send + Sync {
    fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<std::net::SocketAddr>>;
}

/// The system resolver.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemLookup;

#[cfg(not(target_arch = "wasm32"))]
impl SubmitLookup for SystemLookup {
    fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs;
        (host, port).to_socket_addrs().map(|a| a.collect())
    }
}

/// A send through `ureq`, with rustls and the system's trust roots; no cookies, no proxy
/// credentials, no ambient headers, no redirects of its own and a 30-second ceiling.
#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
pub struct UreqTransport {
    lookup: std::sync::Arc<dyn SubmitLookup>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
impl UreqTransport {
    pub fn new(lookup: std::sync::Arc<dyn SubmitLookup>) -> UreqTransport {
        UreqTransport { lookup }
    }

    /// The real transport: the system's DNS.
    pub fn system() -> UreqTransport {
        UreqTransport::new(std::sync::Arc::new(SystemLookup))
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
impl SubmitTransport for UreqTransport {
    fn send(&self, request: &SubmitRequest<'_>) -> Result<SubmitResponse, TransportError> {
        // The transport checks the destination itself too: no caller reaches the network with a
        // URL the rules refuse, whatever it passed to `send_submit_with`.
        let host = match check_submit_url(request.url) {
            Ok(host) => host,
            Err(
                SubmitUrlError::Unencrypted { .. }
                | SubmitUrlError::PrivateAddress { .. }
                | SubmitUrlError::UnsupportedScheme,
            ) => {
                return Err(TransportError::Network);
            }
        };
        let refused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .build();
        let agent = ureq::Agent::with_parts(
            config,
            (),
            SafeResolver {
                lookup: self.lookup.clone(),
                refused: refused.clone(),
            },
        );
        let result = if request.method == "GET" {
            let builder = match request.content_type {
                Some(ct) => agent.get(request.url).header("Content-Type", ct),
                None => agent.get(request.url),
            };
            builder.call()
        } else {
            let builder = match request.content_type {
                Some(ct) => agent.post(request.url).header("Content-Type", ct),
                None => agent.post(request.url),
            };
            builder.send(request.body)
        };
        match result {
            Ok(response) => Ok(SubmitResponse {
                status: response.status().as_u16(),
                location: response
                    .headers()
                    .get("location")
                    .and_then(|l| l.to_str().ok())
                    .map(str::to_string),
            }),
            Err(_) if refused.load(std::sync::atomic::Ordering::SeqCst) => {
                Err(TransportError::PrivateAddress { host })
            }
            Err(_) => Err(TransportError::Network),
        }
    }
}

/// Resolves a name and refuses every answer that is local or private: `ureq` connects to the
/// exact address returned, so a name that resolves to `127.0.0.1` or a LAN address never gets a
/// connection (DNS rebinding), while TLS still checks the certificate against the name.
#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
struct SafeResolver {
    lookup: std::sync::Arc<dyn SubmitLookup>,
    refused: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
impl std::fmt::Debug for SafeResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SafeResolver").finish_non_exhaustive()
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
impl ureq::unversioned::resolver::Resolver for SafeResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let authority = uri.authority().ok_or(ureq::Error::HostNotFound)?;
        let host = authority.host();
        let port = authority
            .port_u16()
            .or_else(|| match uri.scheme_str() {
                Some("https") => Some(443),
                Some("http") => Some(80),
                _ => None,
            })
            .ok_or(ureq::Error::HostNotFound)?;
        let literal = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        let addrs: Vec<std::net::SocketAddr> = if let Ok(ip) = literal.parse::<std::net::IpAddr>() {
            vec![std::net::SocketAddr::new(ip, port)]
        } else {
            self.lookup
                .resolve(host, port)
                .map_err(|_| ureq::Error::HostNotFound)?
        };
        if addrs.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        let mut out = ureq::unversioned::resolver::Resolver::empty(self);
        for addr in addrs {
            if reader_core::url::is_blocked_ip(addr.ip()) {
                self.refused
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                return Err(ureq::Error::HostNotFound);
            }
            out.push(addr);
        }
        Ok(out)
    }
}

/// Send a prepared submit, re-checking every destination (including each redirect) inside this
/// call: a caller cannot bypass a rule by preparing its own request.
#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
pub fn send_submit(request: &PreparedSubmit) -> SubmitOutcome {
    send_submit_with(request, &UreqTransport::system())
}

/// [`send_submit`] over a given transport (tests script one; the app always uses ureq).
#[cfg(not(target_arch = "wasm32"))]
pub fn send_submit_with(
    request: &PreparedSubmit,
    transport: &dyn SubmitTransport,
) -> SubmitOutcome {
    let mut current = request.url.clone();
    let mut host = match check_submit_url(&current) {
        Ok(host) => host,
        Err(SubmitUrlError::Unencrypted { host }) => return SubmitOutcome::Unencrypted { host },
        Err(SubmitUrlError::PrivateAddress { host }) => {
            return SubmitOutcome::PrivateAddress { host };
        }
        Err(SubmitUrlError::UnsupportedScheme) => {
            return SubmitOutcome::NetworkError {
                host: request.host.clone(),
            };
        }
    };
    let mut hops = 0usize;
    loop {
        let response = match transport.send(&SubmitRequest {
            url: &current,
            method: request.method,
            body: &request.body,
            content_type: request.content_type,
        }) {
            Ok(response) => response,
            Err(TransportError::PrivateAddress { host }) => {
                return SubmitOutcome::PrivateAddress { host };
            }
            Err(TransportError::Network) => {
                return SubmitOutcome::NetworkError { host: host.clone() };
            }
        };
        if (300..400).contains(&response.status) {
            let Some(location) = response.location else {
                return SubmitOutcome::HttpError {
                    host: host.clone(),
                    status: response.status,
                };
            };
            if hops >= MAX_REDIRECTS {
                return SubmitOutcome::NetworkError { host: host.clone() };
            }
            let Some(next) = resolve_location(&current, &location) else {
                return SubmitOutcome::NetworkError { host: host.clone() };
            };
            host = match check_submit_url(&next) {
                Ok(host) => host,
                Err(SubmitUrlError::Unencrypted { host }) => {
                    return SubmitOutcome::Unencrypted { host };
                }
                Err(SubmitUrlError::PrivateAddress { host }) => {
                    return SubmitOutcome::PrivateAddress { host };
                }
                Err(SubmitUrlError::UnsupportedScheme) => {
                    return SubmitOutcome::NetworkError { host: host.clone() };
                }
            };
            current = next;
            hops += 1;
            continue;
        }
        return if (200..300).contains(&response.status) {
            SubmitOutcome::Sent {
                host,
                status: response.status,
            }
        } else {
            SubmitOutcome::HttpError {
                host,
                status: response.status,
            }
        };
    }
}

/// A redirect's `Location` against the address that answered: absolute, scheme-relative, an
/// absolute path or a relative one. `None` when neither is a web address.
#[cfg(not(target_arch = "wasm32"))]
fn resolve_location(base: &str, location: &str) -> Option<String> {
    let location = location.trim();
    if location.is_empty() {
        return None;
    }
    let lower = location.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(location.to_string());
    }
    if let Some(rest) = location.strip_prefix("//") {
        let scheme = base.split_once("://").map(|(s, _)| s)?;
        return Some(format!("{scheme}://{rest}"));
    }
    // A scheme the loop refuses (mailto:, file:, javascript:) is not a relative path, whatever
    // follows it: hand it on as written and `check_submit_url` says so.
    if let Some(colon) = location.find(':')
        && !location[..colon].contains('/')
    {
        return Some(location.to_string());
    }
    if !location.starts_with('/') {
        // A relative path replaces the last segment; a bare query or fragment keeps the path.
        if location.starts_with('?') || location.starts_with('#') {
            let base = base.split('#').next().unwrap_or(base);
            if location.starts_with('?') {
                return Some(format!(
                    "{}{}",
                    base.split('?').next().unwrap_or(base),
                    location
                ));
            }
            return Some(format!("{base}{location}"));
        }
    }
    let (rest_after_scheme, scheme_len) = base.split_once("://").map(|(s, r)| (r, s.len() + 3))?;
    let authority_end = rest_after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(rest_after_scheme.len());
    let origin = &base[..scheme_len + authority_end];
    if location.starts_with('/') {
        return Some(format!("{origin}{location}"));
    }
    let path = &rest_after_scheme[authority_end..];
    let path = path.split(['?', '#']).next().unwrap_or("");
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    Some(format!("{origin}{dir}{location}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> crate::edit::EditDoc {
        // A form with a text field, a check box and a push button, and a page to hold them.
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R] >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [4 0 R 5 0 R 6 0 R] >>",
            "<< /FT /Tx /T (name) /V (Ada) /Type /Annot /Subtype /Widget /Rect [10 10 100 30] /P 3 0 R >>",
            "<< /FT /Btn /T (agree) /V /Yes /Type /Annot /Subtype /Widget /Rect [10 40 30 60] /P 3 0 R /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> >>",
            "<< /FT /Btn /T (send) /Ff 65536 /Type /Annot /Subtype /Widget /Rect [10 70 100 90] /P 3 0 R >>",
            "<< /Length 0 >>\nstream\n\nendstream",
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        crate::edit::open(std::sync::Arc::new(crate::Bytes::Owned(out)), None, None).expect("open")
    }

    #[test]
    fn a_click_prepares_each_format_and_an_automatic_one_is_refused() {
        let doc = doc();
        assert_eq!(
            prepare_submit(&doc, "https://forms.example.org/s", &[], 0, false),
            Ok(SubmitDecision::Refused(SubmitRefusal::Automatic {
                host: "forms.example.org".into()
            }))
        );
        assert_eq!(
            prepare_submit(&doc, "http://forms.example.org/s", &[], 0, true),
            Ok(SubmitDecision::Refused(SubmitRefusal::Unencrypted {
                host: "forms.example.org".into()
            }))
        );
        assert_eq!(
            prepare_submit(&doc, "https://192.168.1.1/s", &[], 0, true),
            Ok(SubmitDecision::Refused(SubmitRefusal::PrivateAddress {
                host: "192.168.1.1".into()
            }))
        );
        assert_eq!(
            prepare_submit(&doc, "mailto:a@b.com", &[], 0, true),
            Ok(SubmitDecision::Refused(SubmitRefusal::UnsupportedScheme))
        );

        let Ok(SubmitDecision::Confirm(fdf)) =
            prepare_submit(&doc, "https://forms.example.org/s", &[], 0, true)
        else {
            panic!("confirm")
        };
        assert_eq!(fdf.format, SubmitFormat::Fdf);
        assert_eq!(
            fdf.fields,
            [
                ("name".to_string(), "Ada".to_string()),
                ("agree".to_string(), "Yes".to_string())
            ]
        );
        assert!(
            String::from_utf8_lossy(&fdf.body)
                .starts_with("%FDF-1.2\n1 0 obj\n<< /FDF << /Fields [")
        );

        let Ok(SubmitDecision::Confirm(get)) = prepare_submit(
            &doc,
            "https://forms.example.org/s?x=1",
            &[],
            EXPORT_FORMAT | GET_METHOD,
            true,
        ) else {
            panic!("confirm")
        };
        assert_eq!(get.method, "GET");
        assert!(get.body.is_empty());
        assert_eq!(
            get.url,
            "https://forms.example.org/s?x=1&name=Ada&agree=Yes"
        );

        let Ok(SubmitDecision::Confirm(post)) = prepare_submit(
            &doc,
            "https://forms.example.org/s",
            &[],
            EXPORT_FORMAT,
            true,
        ) else {
            panic!("confirm")
        };
        assert_eq!(post.method, "POST");
        assert_eq!(post.body, b"name=Ada&agree=Yes");

        let Ok(SubmitDecision::Confirm(x)) = prepare_submit(
            &doc,
            "https://forms.example.org/s",
            &[],
            EXPORT_FORMAT | XFDF,
            true,
        ) else {
            panic!("confirm")
        };
        assert!(
            String::from_utf8_lossy(&x.body)
                .contains("<field name=\"name\"><value>Ada</value></field>")
        );

        let Ok(SubmitDecision::Confirm(pdf)) =
            prepare_submit(&doc, "https://forms.example.org/s", &[], SUBMIT_PDF, true)
        else {
            panic!("confirm")
        };
        assert!(pdf.whole_document);
        assert!(pdf.fields.is_empty());
        assert!(pdf.body.starts_with(b"%PDF"));
    }

    #[test]
    fn the_fields_list_includes_or_excludes_and_no_saving_happens() {
        let doc = doc();
        let (history, revision) = (doc.history().len(), doc.revision());
        let filter = vec!["agree".to_string()];
        let Ok(SubmitDecision::Confirm(excluded)) =
            prepare_submit(&doc, "https://forms.example.org/s", &filter, 0, true)
        else {
            panic!("confirm")
        };
        assert_eq!(excluded.fields, [("name".to_string(), "Ada".to_string())]);
        let Ok(SubmitDecision::Confirm(included)) =
            prepare_submit(&doc, "https://forms.example.org/s", &filter, INCLUDE, true)
        else {
            panic!("confirm")
        };
        assert_eq!(included.fields, [("agree".to_string(), "Yes".to_string())]);
        assert_eq!(doc.history().len(), history, "preparing is not an edit");
        assert_eq!(doc.revision(), revision);
    }

    #[test]
    fn a_redirect_is_resolved_against_the_address_that_answered() {
        let base = "https://forms.example.org/a/b?q=1";
        assert_eq!(
            resolve_location(base, "https://other.example/z").as_deref(),
            Some("https://other.example/z")
        );
        assert_eq!(
            resolve_location(base, "//other.example/z").as_deref(),
            Some("https://other.example/z")
        );
        assert_eq!(
            resolve_location(base, "/z").as_deref(),
            Some("https://forms.example.org/z")
        );
        assert_eq!(
            resolve_location(base, "z").as_deref(),
            Some("https://forms.example.org/a/z")
        );
        assert_eq!(
            resolve_location(base, "?q=2").as_deref(),
            Some("https://forms.example.org/a/b?q=2")
        );
        assert_eq!(
            resolve_location(base, "javascript:alert(1)"),
            Some("javascript:alert(1)".into())
        );
    }

    #[test]
    fn a_scripted_transport_cannot_send_over_http_or_to_a_private_address() {
        struct Scripted(std::sync::Mutex<Vec<SubmitResponse>>);
        impl SubmitTransport for Scripted {
            fn send(&self, _: &SubmitRequest<'_>) -> Result<SubmitResponse, TransportError> {
                Ok(self.0.lock().unwrap().remove(0))
            }
        }
        fn prepared(url: &str) -> PreparedSubmit {
            PreparedSubmit {
                url: url.into(),
                display_url: url.into(),
                host: "forms.example.org".into(),
                format: SubmitFormat::Fdf,
                method: "POST",
                content_type: Some("application/vnd.fdf"),
                body: b"%FDF-1.2".to_vec(),
                whole_document: false,
                fields: vec![],
            }
        }
        let redirect = |location: &str| {
            Scripted(std::sync::Mutex::new(vec![SubmitResponse {
                status: 302,
                location: Some(location.into()),
            }]))
        };
        assert_eq!(
            send_submit_with(
                &prepared("https://forms.example.org/s"),
                &redirect("http://forms.example.org/s")
            ),
            SubmitOutcome::Unencrypted {
                host: "forms.example.org".into()
            }
        );
        assert_eq!(
            send_submit_with(
                &prepared("https://forms.example.org/s"),
                &redirect("https://192.168.1.1/s")
            ),
            SubmitOutcome::PrivateAddress {
                host: "192.168.1.1".into()
            }
        );
        let ok = Scripted(std::sync::Mutex::new(vec![SubmitResponse {
            status: 204,
            location: None,
        }]));
        assert_eq!(
            send_submit_with(&prepared("https://forms.example.org/s"), &ok),
            SubmitOutcome::Sent {
                host: "forms.example.org".into(),
                status: 204
            }
        );
        let fail = Scripted(std::sync::Mutex::new(vec![SubmitResponse {
            status: 500,
            location: None,
        }]));
        assert_eq!(
            send_submit_with(&prepared("https://forms.example.org/s"), &fail),
            SubmitOutcome::HttpError {
                host: "forms.example.org".into(),
                status: 500
            }
        );
        let looped = Scripted(std::sync::Mutex::new(
            (0..4)
                .map(|_| SubmitResponse {
                    status: 302,
                    location: Some("/s".into()),
                })
                .collect(),
        ));
        assert_eq!(
            send_submit_with(&prepared("https://forms.example.org/s"), &looped),
            SubmitOutcome::NetworkError {
                host: "forms.example.org".into()
            }
        );
    }

    #[cfg(feature = "submit")]
    #[test]
    fn a_name_resolving_to_a_private_address_never_connects() {
        struct Rebinding;
        impl SubmitLookup for Rebinding {
            fn resolve(&self, _: &str, port: u16) -> std::io::Result<Vec<std::net::SocketAddr>> {
                Ok(vec![
                    format!("127.0.0.1:{port}").parse().unwrap(),
                    format!("169.254.169.254:{port}").parse().unwrap(),
                ])
            }
        }
        let transport = UreqTransport::new(std::sync::Arc::new(Rebinding));
        let prepared = PreparedSubmit {
            url: "https://forms.example.org/s".into(),
            display_url: "https://forms.example.org/s".into(),
            host: "forms.example.org".into(),
            format: SubmitFormat::Fdf,
            method: "POST",
            content_type: Some("application/vnd.fdf"),
            body: b"%FDF-1.2".to_vec(),
            whole_document: false,
            fields: vec![],
        };
        assert_eq!(
            send_submit_with(&prepared, &transport),
            SubmitOutcome::PrivateAddress {
                host: "forms.example.org".into()
            }
        );
    }
}
