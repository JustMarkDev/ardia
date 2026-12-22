pub mod redirects;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::AsyncReadExt as _;
use futures::FutureExt as _;
use http_client::{
    AsyncBody, HttpClient, HttpRequestExt as _, Method, RedirectPolicy, Request, Url,
};

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub status: u16,
    pub location: Option<String>,
}

impl Fetched {
    pub fn redirected(&self) -> bool {
        (300..400).contains(&self.status)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    Unreachable(String),
    TimedOut,
}

pub trait Transport: Send + Sync {
    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<Reply, NetError>;

    fn fetch_into(
        &self,
        url: &str,
        _deadline: Duration,
        sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<Fetched, NetError> {
        let reply = self.send("GET", url, &[], None)?;
        let fetched = Fetched {
            status: reply.status,
            location: reply.header("location").map(str::to_owned),
        };
        if reply.ok() {
            sink(&reply.body).map_err(|e| NetError::Unreachable(e.to_string()))?;
        }
        Ok(fetched)
    }
}

pub struct HttpTransport {
    client: Arc<dyn HttpClient>,
}

impl HttpTransport {
    pub fn new() -> Option<HttpTransport> {
        let agent = format!("Ardia/{}", crate::cli::current_app_version());
        let client = reqwest_client::ReqwestClient::user_agent(&agent).ok()?;
        Some(HttpTransport {
            client: Arc::new(client),
        })
    }
}

pub struct SharedTransport;

impl Transport for SharedTransport {
    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<Reply, NetError> {
        shared()
            .ok_or_else(|| NetError::Unreachable("no HTTP client".to_owned()))?
            .send(method, url, headers, body)
    }

    fn fetch_into(
        &self,
        url: &str,
        deadline: Duration,
        sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<Fetched, NetError> {
        shared()
            .ok_or_else(|| NetError::Unreachable("no HTTP client".to_owned()))?
            .fetch_into(url, deadline, sink)
    }
}

pub fn shared_when_first_used() -> Option<Arc<dyn Transport>> {
    Some(Arc::new(SharedTransport))
}

pub fn shared() -> Option<Arc<dyn Transport>> {
    static SHARED: OnceLock<Option<Arc<dyn Transport>>> = OnceLock::new();
    SHARED
        .get_or_init(|| HttpTransport::new().map(|t| Arc::new(t) as Arc<dyn Transport>))
        .clone()
}

fn timer(after: Duration) -> futures::channel::oneshot::Receiver<()> {
    crate::counted::sleep_under("net-timeout", after)
}

impl Transport for HttpTransport {
    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<Reply, NetError> {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::Network);
        let method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
        let mut current = Url::parse(url).map_err(|e| NetError::Unreachable(e.to_string()))?;
        let client = Arc::clone(&self.client);
        let work = async move {
            let follows = method == Method::GET && body.is_none();
            let mut body = body;
            let mut visited = vec![current.clone()];
            let response = loop {
                let mut builder = Request::builder()
                    .method(method.clone())
                    .uri(current.as_str())
                    .follow_redirects(RedirectPolicy::NoFollow);
                for (name, value) in headers {
                    builder = builder.header(*name, value.as_str());
                }
                let request = builder
                    .body(body.take().map_or_else(AsyncBody::empty, AsyncBody::from))
                    .map_err(|e| NetError::Unreachable(e.to_string()))?;
                let response = client
                    .send(request)
                    .await
                    .map_err(|e| NetError::Unreachable(e.to_string()))?;
                let next = redirects::next_hop(&visited, &response).filter(|next| {
                    follows && (headers.is_empty() || next.origin() == current.origin())
                });
                let Some(next) = next else {
                    break response;
                };
                visited.push(next.clone());
                current = next;
            };
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .filter_map(|(k, v)| {
                    Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_owned()))
                })
                .collect();
            let mut body = Vec::new();
            let mut stream = response.into_body();
            stream
                .read_to_end(&mut body)
                .await
                .map_err(|e| NetError::Unreachable(e.to_string()))?;
            Ok(Reply {
                status,
                headers,
                body,
            })
        };
        let deadline = timer(REQUEST_TIMEOUT);
        futures::executor::block_on(async move {
            futures::select! {
                reply = work.fuse() => reply,
                _ = deadline.fuse() => Err(NetError::TimedOut),
            }
        })
    }

    fn fetch_into(
        &self,
        url: &str,
        deadline: Duration,
        sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<Fetched, NetError> {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::Network);
        let request = Request::builder()
            .method(Method::GET)
            .uri(url)
            .follow_redirects(RedirectPolicy::NoFollow)
            .body(AsyncBody::empty())
            .map_err(|e| NetError::Unreachable(e.to_string()))?;
        let client = Arc::clone(&self.client);
        let work = async move {
            let response = client
                .send(request)
                .await
                .map_err(|e| NetError::Unreachable(e.to_string()))?;
            let fetched = Fetched {
                status: response.status().as_u16(),
                location: response
                    .headers()
                    .get("location")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned),
            };
            if !(200..300).contains(&fetched.status) {
                return Ok(fetched);
            }
            let mut stream = response.into_body();
            let mut chunk = vec![0u8; STREAM_CHUNK_BYTES];
            loop {
                let read = stream
                    .read(&mut chunk)
                    .await
                    .map_err(|e| NetError::Unreachable(e.to_string()))?;
                if read == 0 {
                    return Ok(fetched);
                }
                sink(&chunk[..read]).map_err(|e| NetError::Unreachable(e.to_string()))?;
            }
        };
        let deadline = timer(deadline);
        futures::executor::block_on(async move {
            futures::select! {
                fetched = work.fuse() => fetched,
                _ = deadline.fuse() => Err(NetError::TimedOut),
            }
        })
    }
}

pub use ardia_sync::oauth::{encode, form};

#[cfg(test)]
pub mod stub {
    use super::*;
    use parking_lot::Mutex;

    pub type Handler = Box<dyn Fn(&str, &str, Option<&[u8]>) -> Reply + Send + Sync>;
    pub type Call = (String, String, Vec<(String, String)>, Option<Vec<u8>>);

    pub struct StubTransport {
        pub handler: Handler,
        pub calls: Mutex<Vec<Call>>,
    }

    impl StubTransport {
        pub fn new(handler: Handler) -> Arc<StubTransport> {
            Arc::new(StubTransport {
                handler,
                calls: Mutex::new(Vec::new()),
            })
        }
    }

    impl Transport for StubTransport {
        fn send(
            &self,
            method: &str,
            url: &str,
            headers: &[(&str, String)],
            body: Option<Vec<u8>>,
        ) -> Result<Reply, NetError> {
            self.calls.lock().push((
                method.to_owned(),
                url.to_owned(),
                headers
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), v.clone()))
                    .collect(),
                body.clone(),
            ));
            Ok((self.handler)(method, url, body.as_deref()))
        }
    }

    pub fn json(status: u16, value: serde_json::Value) -> Reply {
        Reply {
            status,
            headers: HashMap::new(),
            body: value.to_string().into_bytes(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) mod server;

    use super::*;
    use server::{Server, done, redirect, serve};

    fn transport() -> HttpTransport {
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap();
        HttpTransport {
            client: Arc::new(reqwest_client::ReqwestClient::from(client)),
        }
    }

    fn get(server: &Server, headers: &[(&str, String)]) -> Reply {
        transport()
            .send("GET", &format!("{}/start", server.base), headers, None)
            .unwrap()
    }

    #[test]
    fn a_plain_get_follows_https_to_another_host_but_never_to_http() {
        let plain = serve(false, vec![("/end", done())]);
        let last = serve(
            true,
            vec![
                ("/end", done()),
                ("/down", redirect(302, &format!("{}/end", plain.base))),
            ],
        );
        let start = |location: String| serve(true, vec![("/start", redirect(302, &location))]);

        let across = get(&start(format!("{}/end", last.base)), &[]);
        assert_eq!((across.status, across.text().as_str()), (200, "done"));

        let first_hop = get(&start(format!("{}/end", plain.base)), &[]);
        assert_eq!(first_hop.status, 302);
        let later_hop = get(&start(format!("{}/down", last.base)), &[]);
        assert_eq!(later_hop.status, 302);
        assert_eq!(last.requests().len(), 2);
        assert_eq!(plain.requests(), Vec::<String>::new());
    }

    #[test]
    fn a_get_with_headers_follows_only_on_its_own_host() {
        let token = [("Authorization", "Bearer secret".to_owned())];
        let same = serve(
            true,
            vec![("/start", redirect(301, "/end")), ("/end", done())],
        );
        assert_eq!(get(&same, &token).status, 200);
        let seen = same.requests();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|request| request.contains("Bearer secret")));

        let other = serve(true, vec![("/end", done())]);
        for headers in [&token[..], &[("x-ingest-key", "key".to_owned())]] {
            let start = serve(
                true,
                vec![("/start", redirect(302, &format!("{}/end", other.base)))],
            );
            assert_eq!(get(&start, headers).status, 302);
        }
        assert_eq!(other.requests(), Vec::<String>::new());
    }

    #[test]
    fn a_request_with_a_body_is_sent_once() {
        let other = serve(true, vec![("/end", done())]);
        for status in [301, 302, 303, 307, 308] {
            let start = serve(
                true,
                vec![("/start", redirect(status, &format!("{}/end", other.base)))],
            );
            let reply = transport()
                .send(
                    "POST",
                    &format!("{}/start", start.base),
                    &[("x-ingest-key", "key".to_owned())],
                    Some(b"private".to_vec()),
                )
                .unwrap();
            assert_eq!(reply.status, status);
            assert!(start.requests()[0].ends_with("private"));
        }
        assert_eq!(other.requests(), Vec::<String>::new());
    }

    #[test]
    fn forms_encode_like_encode_uri_component() {
        assert_eq!(form(&[("a b", "c&d"), ("x", "é")]), "a%20b=c%26d&x=%C3%A9");
    }

    #[test]
    fn reply_headers_are_case_insensitive() {
        let mut reply = Reply::default();
        reply
            .headers
            .insert("x-ratelimit-remaining".into(), "0".into());
        assert_eq!(reply.header("X-RateLimit-Remaining"), Some("0"));
    }
}
