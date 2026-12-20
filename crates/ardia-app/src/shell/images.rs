use futures::{AsyncReadExt as _, FutureExt as _, future::BoxFuture};
use http_client::{AsyncBody, Request, Response};
use std::sync::Arc;

pub(super) fn install(cx: &mut gpui::App) {
    let agent = format!("Ardia/{}", crate::cli::current_app_version());
    let executor = cx.background_executor().clone();
    let fallback = cx.http_client();
    cx.set_http_client(Arc::new(BoundedImageHttpClient::new(async move {
        executor
            .spawn_with_priority(gpui::Priority::Low, async move {
                reqwest_client::ReqwestClient::user_agent(&agent)
                    .map(|client| Arc::new(client) as ImageClient)
                    .unwrap_or(fallback)
            })
            .await
    })));
}

pub(crate) const MAX_GPUI_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_GPUI_IMAGE_DIM: u32 = 8192;
pub(crate) const MAX_GPUI_IMAGE_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_IN_FLIGHT_GPUI_HTTP: usize = 16;
const MAX_GPUI_IMAGE_REDIRECTS: usize = 5;
const GPUI_IMAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

struct LimiterState {
    active: usize,
    waiters: std::collections::VecDeque<futures::channel::oneshot::Sender<ImageFetchSlot>>,
}

pub(crate) struct ImageFetchLimiter {
    max: usize,
    state: parking_lot::Mutex<LimiterState>,
}

pub(crate) struct ImageFetchSlot {
    limiter: Option<Arc<ImageFetchLimiter>>,
}

impl Drop for ImageFetchSlot {
    fn drop(&mut self) {
        if let Some(limiter) = self.limiter.take() {
            limiter.release();
        }
    }
}

impl ImageFetchLimiter {
    pub(crate) fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max: max.max(1),
            state: parking_lot::Mutex::new(LimiterState {
                active: 0,
                waiters: std::collections::VecDeque::new(),
            }),
        })
    }

    pub(crate) fn acquire(self: &Arc<Self>) -> BoxFuture<'static, ImageFetchSlot> {
        let mut state = self.state.lock();
        if state.active < self.max {
            state.active += 1;
            drop(state);
            let slot = ImageFetchSlot {
                limiter: Some(Arc::clone(self)),
            };
            return async move { slot }.boxed();
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        state.waiters.push_back(tx);
        drop(state);
        let limiter = Arc::clone(self);
        async move {
            match rx.await {
                Ok(slot) => slot,
                Err(_) => limiter.acquire().await,
            }
        }
        .boxed()
    }

    fn release(self: &Arc<Self>) {
        loop {
            let waiter = {
                let mut state = self.state.lock();
                match state.waiters.pop_front() {
                    Some(tx) => Some(tx),
                    None => {
                        state.active = state.active.saturating_sub(1);
                        None
                    }
                }
            };
            let Some(tx) = waiter else {
                return;
            };
            let handoff = ImageFetchSlot {
                limiter: Some(Arc::clone(self)),
            };
            match tx.send(handoff) {
                Ok(()) => return,
                Err(mut returned) => {
                    returned.limiter = None;
                }
            }
        }
    }
}

type ImageClient = Arc<dyn http_client::HttpClient>;

struct BoundedImageHttpClient {
    inner: futures::future::Shared<BoxFuture<'static, ImageClient>>,
    limiter: Arc<ImageFetchLimiter>,
    max_bytes: usize,
    timeout: std::time::Duration,
}

impl BoundedImageHttpClient {
    fn new(init: impl Future<Output = ImageClient> + Send + 'static) -> Self {
        Self {
            inner: init.boxed().shared(),
            limiter: ImageFetchLimiter::new(MAX_IN_FLIGHT_GPUI_HTTP),
            max_bytes: MAX_GPUI_IMAGE_BYTES,
            timeout: GPUI_IMAGE_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_limits(inner: ImageClient, max_in_flight: usize, max_bytes: usize) -> Self {
        Self::with_limits_and_timeout(inner, max_in_flight, max_bytes, GPUI_IMAGE_TIMEOUT)
    }

    #[cfg(test)]
    fn with_limits_and_timeout(
        inner: ImageClient,
        max_in_flight: usize,
        max_bytes: usize,
        timeout: std::time::Duration,
    ) -> Self {
        Self {
            limiter: ImageFetchLimiter::new(max_in_flight),
            max_bytes,
            timeout,
            ..Self::new(std::future::ready(inner))
        }
    }
}

pub(crate) fn check_decoded_image_dimensions(bytes: &[u8]) -> anyhow::Result<u64> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    if reader.format().is_some() {
        let (width, height) = reader.into_dimensions()?;
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if width > MAX_GPUI_IMAGE_DIM
            || height > MAX_GPUI_IMAGE_DIM
            || pixels > MAX_GPUI_IMAGE_PIXELS
        {
            anyhow::bail!("image dimensions {width}x{height} exceed limit");
        }
        return Ok(pixels.saturating_mul(4));
    }
    Ok(bytes.len() as u64)
}

fn validate_redirect_target(
    current: &http_client::Url,
    initial_host: &str,
    location: &str,
) -> anyhow::Result<http_client::Url> {
    let next = current
        .join(location)
        .map_err(|error| anyhow::anyhow!("invalid image redirect target: {error}"))?;
    if !matches!(next.scheme(), "http" | "https") {
        anyhow::bail!("unsupported image redirect scheme");
    }
    if current.scheme() == "https" && next.scheme() == "http" {
        anyhow::bail!("image redirect downgrade refused");
    }
    let next_host = next
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("image redirect missing host"))?;
    if !next_host.eq_ignore_ascii_case(initial_host) {
        anyhow::bail!("cross-host image redirect refused");
    }
    let port_allowed = next.port() == current.port()
        || (current.scheme() == "http"
            && next.scheme() == "https"
            && current.port().is_none()
            && next.port().is_none());
    if !port_allowed {
        anyhow::bail!("cross-port image redirect refused");
    }
    Ok(next)
}

impl http_client::HttpClient for BoundedImageHttpClient {
    fn send(
        &self,
        mut req: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        use http_client::{HttpRequestExt as _, RedirectPolicy};

        let limiter = Arc::clone(&self.limiter);
        let inner = self.inner.clone();
        let max_bytes = self.max_bytes;
        let requested_policy = req
            .extensions()
            .get::<RedirectPolicy>()
            .cloned()
            .unwrap_or(RedirectPolicy::NoFollow);
        req.extensions_mut().insert(RedirectPolicy::NoFollow);
        let max_hops = match requested_policy {
            RedirectPolicy::NoFollow => 0,
            RedirectPolicy::FollowLimit(limit) => (limit as usize).min(MAX_GPUI_IMAGE_REDIRECTS),
            RedirectPolicy::FollowAll => MAX_GPUI_IMAGE_REDIRECTS,
        };
        let effective_timeout = req
            .extensions()
            .get::<http_client::RequestTimeout>()
            .map_or(self.timeout, |given| given.0.min(self.timeout));
        req.extensions_mut()
            .insert(http_client::RequestTimeout(effective_timeout));
        let original_headers = req.headers().clone();
        let mut method = req.method().clone();
        let initial_uri = req.uri().to_string();
        async move {
            let _slot = limiter.acquire().await;
            let fetch_work = async move {
                let mut current_url = http_client::Url::parse(&initial_uri)
                    .map_err(|error| anyhow::anyhow!("invalid image url: {error}"))?;
                if !matches!(current_url.scheme(), "http" | "https") {
                    anyhow::bail!("unsupported image url scheme");
                }
                let initial_host = current_url
                    .host_str()
                    .ok_or_else(|| anyhow::anyhow!("image url missing host"))?
                    .to_ascii_lowercase();
                let inner = inner.await;
                let mut current_req = req;
                let response = {
                    let mut hop = 0usize;
                    loop {
                        let response = inner.send(current_req).await?;
                        let status = response.status();
                        let location = response
                            .headers()
                            .get(http_client::http::header::LOCATION)
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned);
                        if status.is_redirection()
                            && let Some(location) = location
                        {
                            if max_hops == 0 {
                                break response;
                            }
                            if hop >= max_hops {
                                anyhow::bail!("too many image redirects");
                            }
                            let next_url =
                                validate_redirect_target(&current_url, &initial_host, &location)?;
                            if matches!(status.as_u16(), 301..=303) {
                                method = http_client::Method::GET;
                            }
                            let mut builder = Request::builder()
                                .method(method.clone())
                                .uri(next_url.as_str())
                                .follow_redirects(RedirectPolicy::NoFollow)
                                .timeout(effective_timeout);
                            if let Some(headers) = builder.headers_mut() {
                                for (name, value) in &original_headers {
                                    headers.append(name.clone(), value.clone());
                                }
                            }
                            current_req = builder.body(AsyncBody::empty())?;
                            current_url = next_url;
                            hop += 1;
                            continue;
                        }
                        break response;
                    }
                };
                if let Some(len) = response
                    .headers()
                    .get(http_client::http::header::CONTENT_LENGTH)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|text| text.trim().parse::<u64>().ok())
                    && len > max_bytes as u64
                {
                    anyhow::bail!("image response exceeds byte limit");
                }
                let (parts, body) = response.into_parts();
                let mut bytes = Vec::new();
                body.take(max_bytes.saturating_add(1) as u64)
                    .read_to_end(&mut bytes)
                    .await?;
                if bytes.len() > max_bytes {
                    anyhow::bail!("image response exceeds byte limit");
                }
                if parts.status.is_success() {
                    check_decoded_image_dimensions(&bytes)?;
                }
                Ok(Response::from_parts(parts, AsyncBody::from(bytes)))
            };
            let deadline = crate::counted::sleep_under("image-fetch-timeout", effective_timeout);
            futures::select! {
                outcome = fetch_work.fuse() => outcome,
                _ = deadline.fuse() => Err(anyhow::anyhow!("image fetch timed out")),
            }
        }
        .boxed()
    }

    fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
        self.inner.peek().and_then(|client| client.user_agent())
    }

    fn proxy(&self) -> Option<&http_client::Url> {
        self.inner.peek().and_then(|client| client.proxy())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn launch_image_client_waits_for_a_valid_request_and_shares_initialization() {
        use futures::FutureExt as _;
        use http_client::{AsyncBody, HttpClient as _};
        use std::sync::Arc;

        let (started, mut starting) = futures::channel::oneshot::channel();
        let (ready, wait) = futures::channel::oneshot::channel();
        let client = super::BoundedImageHttpClient::new(async move {
            started.send(()).unwrap();
            wait.await.unwrap();
            Arc::new(http_client::BlockedHttpClient) as super::ImageClient
        });
        let request = || client.get("https://example.com/image", AsyncBody::empty(), false);
        assert!(client.user_agent().is_none());
        assert!(client.proxy().is_none());
        let invalid = client.get("file:///image", AsyncBody::empty(), false);
        assert!(invalid.now_or_never().unwrap().is_err());
        assert_eq!(starting.try_recv().unwrap(), None);

        let mut first = request();
        let mut second = request();
        assert!(first.as_mut().now_or_never().is_none());
        assert_eq!(starting.try_recv().unwrap(), Some(()));
        assert!(second.as_mut().now_or_never().is_none());
        drop(first);
        ready.send(()).unwrap();
        for response in [second, request()] {
            let error = futures::executor::block_on(response).err().unwrap();
            assert_eq!(
                error.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::PermissionDenied
            );
        }
        assert!(client.inner.peek().is_some());
    }

    #[test]
    fn bounded_image_http_client_enforces_size_concurrency_and_dimension_limits() {
        use super::{BoundedImageHttpClient, check_decoded_image_dimensions};
        use futures::FutureExt as _;
        use http_client::{AsyncBody, HttpClient, Request, Response};
        use std::sync::Arc;

        struct StubClient {
            body: Vec<u8>,
            content_length: Option<u64>,
        }

        impl HttpClient for StubClient {
            fn send(
                &self,
                _req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let body = self.body.clone();
                let content_length = self.content_length;
                async move {
                    let mut builder = Response::builder().status(200);
                    if let Some(len) = content_length {
                        builder = builder.header("content-length", len.to_string());
                    }
                    Ok(builder.body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let oversized = BoundedImageHttpClient::with_limits(
            Arc::new(StubClient {
                body: vec![0u8; 64],
                content_length: None,
            }),
            4,
            32,
        );
        let req = Request::get("https://example.com/huge.bin")
            .body(AsyncBody::empty())
            .unwrap();
        assert!(futures::executor::block_on(oversized.send(req)).is_err());

        let header_oversized = BoundedImageHttpClient::with_limits(
            Arc::new(StubClient {
                body: vec![0u8; 8],
                content_length: Some(100),
            }),
            4,
            32,
        );
        let req = Request::get("https://example.com/header.bin")
            .body(AsyncBody::empty())
            .unwrap();
        assert!(futures::executor::block_on(header_oversized.send(req)).is_err());

        let mut tiny_png = Vec::new();
        image::RgbaImage::new(16, 16)
            .write_to(
                &mut std::io::Cursor::new(&mut tiny_png),
                image::ImageFormat::Png,
            )
            .unwrap();
        assert!(check_decoded_image_dimensions(&tiny_png).is_ok());

        let mut bomb_png = tiny_png.clone();
        bomb_png[16..20].copy_from_slice(&20_000u32.to_be_bytes());
        bomb_png[20..24].copy_from_slice(&20_000u32.to_be_bytes());
        let mut crc = 0xffff_ffffu32;
        for &byte in &bomb_png[12..29] {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        bomb_png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        let bomb_err = check_decoded_image_dimensions(&bomb_png).unwrap_err();
        assert!(
            bomb_err.to_string().contains("exceed limit"),
            "unexpected error: {bomb_err}"
        );

        struct GatedStub {
            gate: parking_lot::Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
            body: Vec<u8>,
        }

        impl HttpClient for GatedStub {
            fn send(
                &self,
                req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let rx = if req.uri().path() == "/first" {
                    self.gate.lock().take()
                } else {
                    None
                };
                let body = self.body.clone();
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let (release_tx, release_rx) = futures::channel::oneshot::channel();
        let queued = BoundedImageHttpClient::with_limits(
            Arc::new(GatedStub {
                gate: parking_lot::Mutex::new(Some(release_rx)),
                body: tiny_png.clone(),
            }),
            1,
            1024,
        );
        let first_req = Request::get("https://example.com/first")
            .body(AsyncBody::empty())
            .unwrap();
        let second_req = Request::get("https://example.com/second")
            .body(AsyncBody::empty())
            .unwrap();
        let first_fut = queued.send(first_req);
        let second_fut = queued.send(second_req);
        let (first_res, second_res) = futures::executor::block_on(async move {
            let releaser = async move {
                let _ = release_tx.send(());
            };
            let (a, b, _) = futures::future::join3(first_fut, second_fut, releaser).await;
            (a, b)
        });
        assert_eq!(first_res.unwrap().status(), 200);
        assert_eq!(second_res.unwrap().status(), 200);

        struct StallingStub {
            stall: std::sync::atomic::AtomicBool,
            body: Vec<u8>,
        }

        impl HttpClient for StallingStub {
            fn send(
                &self,
                _req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let stall = self.stall.swap(false, std::sync::atomic::Ordering::AcqRel);
                let body = self.body.clone();
                async move {
                    if stall {
                        futures::future::pending::<()>().await;
                    }
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let stalling = BoundedImageHttpClient::with_limits_and_timeout(
            Arc::new(StallingStub {
                stall: std::sync::atomic::AtomicBool::new(true),
                body: tiny_png.clone(),
            }),
            1,
            1024,
            std::time::Duration::from_millis(50),
        );
        let stalled_req = Request::get("https://example.com/stall.png")
            .body(AsyncBody::empty())
            .unwrap();
        let timeout_err = futures::executor::block_on(stalling.send(stalled_req))
            .err()
            .expect("stalled fetch must time out");
        assert!(
            timeout_err.to_string().contains("timed out"),
            "{timeout_err}"
        );
        let recovered_req = Request::get("https://example.com/ok.png")
            .body(AsyncBody::empty())
            .unwrap();
        assert_eq!(
            futures::executor::block_on(stalling.send(recovered_req))
                .unwrap()
                .status(),
            200
        );

        struct RedirectStub {
            location: String,
            body: Vec<u8>,
        }

        impl HttpClient for RedirectStub {
            fn send(
                &self,
                req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let uri = req.uri().to_string();
                let location = self.location.clone();
                let body = self.body.clone();
                async move {
                    if uri.ends_with("/start") {
                        Ok(Response::builder()
                            .status(302)
                            .header("location", location)
                            .body(AsyncBody::empty())?)
                    } else {
                        Ok(Response::builder()
                            .status(200)
                            .body(AsyncBody::from(body))?)
                    }
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        use http_client::{HttpRequestExt as _, RedirectPolicy};
        let cross_host = BoundedImageHttpClient::with_limits(
            Arc::new(RedirectStub {
                location: "https://evil.example/pixel.png".into(),
                body: tiny_png.clone(),
            }),
            4,
            1024,
        );
        let req = Request::builder()
            .uri("https://cdn.example/start")
            .follow_redirects(RedirectPolicy::FollowAll)
            .body(AsyncBody::empty())
            .unwrap();
        let err = futures::executor::block_on(cross_host.send(req))
            .err()
            .expect("cross-host redirect must fail");
        assert!(err.to_string().contains("cross-host"), "{err}");

        let same_host = BoundedImageHttpClient::with_limits(
            Arc::new(RedirectStub {
                location: "/final.png".into(),
                body: tiny_png,
            }),
            4,
            1024,
        );
        let req = Request::builder()
            .uri("https://cdn.example/start")
            .follow_redirects(RedirectPolicy::FollowAll)
            .body(AsyncBody::empty())
            .unwrap();
        let ok = futures::executor::block_on(same_host.send(req)).unwrap();
        assert_eq!(ok.status(), 200);
    }
}
