use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ardia_state::live::{LiveError, LiveErrorKind, LiveSourceId};
use ardia_state::{Action, NewTab, WindowId};
use serde_json::Value;

use super::sources::{
    GithubTokens, GoogleTokens, Net, account, bearer, github_expiry_of, stored_google_tokens,
};
use super::{LiveHub, now_ms};
use crate::net::{encode, form};

pub const GOOGLE_REDIRECT: &str = "http://127.0.0.1:53682/ardia-oauth";
pub const GOOGLE_LISTEN: (&str, u16) = ("127.0.0.1", 53682);
const GOOGLE_PATH: &str = "/ardia-oauth";
const REQUEST_HEAD_LIMIT: usize = 8 * 1024;
const REQUEST_WAIT: Duration = Duration::from_secs(2);
const SIGN_IN_HANDOFF: Duration = Duration::from_secs(5);
static GOOGLE_SIGN_IN: parking_lot::Mutex<()> = parking_lot::const_mutex(());
const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/drive.metadata.readonly";
const GOOGLE_WAIT: Duration = Duration::from_secs(15 * 60);
const POLL: Duration = Duration::from_millis(250);
const ACCEPT_POLL: Duration = Duration::from_millis(50);
const REQUESTS_AT_ONCE: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

fn signed_out(message: &str) -> LiveError {
    LiveError::new(LiveErrorKind::SignedOut, message)
}

fn random_hex(chars: usize) -> String {
    let mut out = String::new();
    while out.len() < chars {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out.truncate(chars);
    out
}

pub use ardia_sync::oauth::pkce_challenge;

pub fn is_google_callback_address(url: &str) -> bool {
    url.strip_prefix(GOOGLE_REDIRECT)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#']))
}

pub fn query_of(url: &str) -> Vec<(String, String)> {
    let search = url
        .split('#')
        .next()
        .unwrap_or("")
        .split_once('?')
        .map_or("", |(_, q)| q);
    url::form_urlencoded::parse(search.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn read_request_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_write_timeout(Some(REQUEST_WAIT)).ok()?;
    let deadline = Instant::now() + REQUEST_WAIT;
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let read = stream.read(&mut chunk).ok().filter(|&n| n > 0)?;
        head.extend_from_slice(&chunk[..read]);
        if head.len() > REQUEST_HEAD_LIMIT {
            return None;
        }
    }
    Some(head)
}

fn request_target(head: &[u8]) -> Option<&str> {
    let end = head.windows(2).position(|w| w == b"\r\n")?;
    let line = &head[..end];
    if line.iter().any(|&b| b == b'\r' || b == b'\n') {
        return None;
    }
    let mut parts = std::str::from_utf8(line).ok()?.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    (method == "GET" && matches!(version, "HTTP/1.0" | "HTTP/1.1") && parts.next().is_none())
        .then_some(target)
}

fn is_google_callback(target: &str) -> bool {
    target.split_once('?').map_or(target, |(path, _)| path) == GOOGLE_PATH
}

fn google_code_of(target: &str, state: &str) -> Option<Result<String, LiveError>> {
    let params = query_of(target);
    let only = |key: &str| {
        let mut values = params.iter().filter(|(k, _)| k == key).map(|(_, v)| v);
        let first = values.next();
        values.next().is_none().then_some(first).flatten()
    };
    if only("state").map(String::as_str) != Some(state) {
        return None;
    }
    Some(
        only("code")
            .filter(|code| !code.is_empty())
            .cloned()
            .ok_or_else(|| signed_out("Google didn't grant access")),
    )
}

fn google_callback_of(head: &[u8]) -> Option<&str> {
    request_target(head).filter(|target| is_google_callback(target))
}

fn answer_google_request(mut stream: TcpStream, state: &str) -> Option<Result<String, LiveError>> {
    let head = read_request_head(&mut stream);
    let target = head.as_deref().and_then(google_callback_of);
    let reply: &[u8] = if target.is_some() {
        b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    } else {
        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    };
    let _ = stream.write_all(reply);
    target.and_then(|target| google_code_of(target, state))
}

pub fn device_start_of(json: &Value) -> Option<DeviceStart> {
    Some(DeviceStart {
        device_code: json.get("device_code")?.as_str()?.to_owned(),
        user_code: json.get("user_code")?.as_str()?.to_owned(),
        verification_uri: json.get("verification_uri")?.as_str()?.to_owned(),
        expires_in: json
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(900),
        interval: json.get("interval").and_then(Value::as_u64).unwrap_or(5),
    })
}

pub enum DevicePoll {
    Token(GithubTokens),
    Wait,
    SlowDown(u64),
    Failed(&'static str),
}

pub fn device_poll_of(json: &Value, interval: u64, client_id: &str, now: i64) -> DevicePoll {
    if let Some(access_token) = json
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let refresh_token = json
            .get("refresh_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return DevicePoll::Token(GithubTokens {
            access_token: access_token.to_owned(),
            refresh_token,
            expires_at: github_expiry_of(json.get("expires_in"), now),
            client_id: (!client_id.is_empty()).then(|| client_id.to_owned()),
        });
    }
    match json.get("error").and_then(Value::as_str) {
        Some("slow_down") => DevicePoll::SlowDown(
            json.get("interval")
                .and_then(Value::as_u64)
                .unwrap_or(interval + 5),
        ),
        Some("authorization_pending") | None => DevicePoll::Wait,
        Some("access_denied") => DevicePoll::Failed("Access was denied"),
        Some(_) => DevicePoll::Failed("GitHub didn't finish signing in"),
    }
}

fn sleep_unless(cancel: &AtomicBool, total: Duration) -> bool {
    let until = Instant::now() + total;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(POLL.min(until.saturating_duration_since(Instant::now())));
    }
    !cancel.load(Ordering::Relaxed)
}

impl LiveHub {
    fn net(&self) -> Result<Net<'_>, LiveError> {
        let transport = self
            .transport
            .as_deref()
            .ok_or_else(|| LiveError::new(LiveErrorKind::Network, "Couldn't connect"))?;
        Ok(Net {
            transport,
            endpoints: &self.endpoints,
            secrets: &self.secrets,
        })
    }

    pub(crate) fn start_github_device_unless(
        &self,
        client_id: &str,
        cancel: Option<&AtomicBool>,
        seq: Option<u64>,
    ) -> Result<DeviceStart, LiveError> {
        let is_cancelled = || {
            cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
                || seq.is_some_and(|s| self.github_connect_seq.load(Ordering::Acquire) != s)
        };
        if is_cancelled() {
            return Err(signed_out("Cancelled"));
        }
        let net = self.net()?;
        let body = form(&[("client_id", client_id), ("scope", "repo read:org")]);
        let (json, _) = net.request(
            "POST",
            &format!("{}/login/device/code", self.endpoints.github_web()),
            &[(
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            )],
            Some(body.into_bytes()),
        )?;
        let start =
            device_start_of(&json).ok_or_else(|| signed_out("GitHub didn't start signing in"))?;
        {
            let _auth = self.github_auth.lock();
            if is_cancelled() {
                return Err(signed_out("Cancelled"));
            }
            let mut guard = self.state.lock();
            if is_cancelled() {
                return Err(signed_out("Cancelled"));
            }
            std::sync::Arc::make_mut(&mut guard).config.github_client_id = client_id.to_owned();
        }
        self.changed(true);
        Ok(start)
    }

    pub fn finish_github_device(
        &self,
        client_id: &str,
        start: &DeviceStart,
        cancel: &AtomicBool,
    ) -> Result<(), LiveError> {
        self.finish_github_device_unless(client_id, start, cancel, None)
    }

    pub(crate) fn finish_github_device_unless(
        &self,
        client_id: &str,
        start: &DeviceStart,
        cancel: &AtomicBool,
        seq: Option<u64>,
    ) -> Result<(), LiveError> {
        let net = self.net()?;
        let seq = seq.unwrap_or_else(|| self.begin_github_connect());
        let is_cancelled = || {
            cancel.load(Ordering::Acquire) || self.github_connect_seq.load(Ordering::Acquire) != seq
        };
        let expires = Instant::now() + Duration::from_secs(start.expires_in);
        let mut interval = start.interval.max(1);
        while Instant::now() < expires {
            if !sleep_unless(cancel, Duration::from_secs(interval)) || is_cancelled() {
                return Err(signed_out("Cancelled"));
            }
            let body = form(&[
                ("client_id", client_id),
                ("device_code", &start.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ]);
            let (json, _) = net.request(
                "POST",
                &format!("{}/login/oauth/access_token", self.endpoints.github_web()),
                &[(
                    "Content-Type",
                    "application/x-www-form-urlencoded".to_owned(),
                )],
                Some(body.into_bytes()),
            )?;
            if is_cancelled() {
                return Err(signed_out("Cancelled"));
            }
            match device_poll_of(&json, interval, client_id, now_ms()) {
                DevicePoll::Token(tokens) => {
                    return self.connect_github_tokens_unless(tokens, Some(cancel), Some(seq));
                }
                DevicePoll::Wait => {}
                DevicePoll::SlowDown(next) => interval = next,
                DevicePoll::Failed(message) => return Err(signed_out(message)),
            }
        }
        Err(signed_out(if is_cancelled() {
            "Cancelled"
        } else {
            "The code expired"
        }))
    }

    pub fn google_consent_url(&self, client_id: &str, challenge: &str, state: &str) -> String {
        let pairs = [
            ("client_id", client_id),
            ("redirect_uri", GOOGLE_REDIRECT),
            ("response_type", "code"),
            ("scope", GOOGLE_SCOPE),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("state", state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ];
        let query = pairs
            .iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        format!("{}?{query}", self.endpoints.google_auth())
    }

    pub fn connect_google(
        &self,
        window: &WindowId,
        client_id: &str,
        client_secret: &str,
        cancel: &AtomicBool,
    ) -> Result<(), LiveError> {
        let store = self
            .store
            .clone()
            .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "Open a browser window first"))?;
        let port_busy = || {
            ardia_telemetry::counts::count("live_google_sign_in_port_busy");
            LiveError::new(
                LiveErrorKind::Other,
                "Another sign-in is using Google's sign-in port",
            )
        };
        let one_sign_in = GOOGLE_SIGN_IN
            .try_lock_for(SIGN_IN_HANDOFF)
            .ok_or_else(port_busy)?;
        let listener = TcpListener::bind(GOOGLE_LISTEN)
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|problem| {
                log::warn!("couldn't listen for Google's sign-in reply: {problem}");
                port_busy()
            })?;
        let verifier = random_hex(64);
        let state = random_hex(32);
        let url = self.google_consent_url(client_id, &pkce_challenge(&verifier), &state);
        let tab = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url),
                    ..NewTab::default()
                },
            })
            .ok()
            .and_then(|outcome| outcome.tab)
            .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "Open a browser window first"))?;
        let close = |store: &ardia_state::BrowserStore| {
            if store.snapshot().tab(tab.as_str()).is_some() {
                let _ = store.dispatch(Action::ForgetTabs {
                    tabs: vec![tab.clone()],
                });
            }
        };
        let state: Arc<str> = Arc::from(state);
        let (replied, replies) = mpsc::channel();
        let answering = Arc::new(AtomicUsize::new(0));
        let mut accept_failed = false;
        let started = Instant::now();
        let callback = loop {
            if cancel.load(Ordering::Relaxed) {
                close(&store);
                return Err(signed_out("Cancelled"));
            }
            if started.elapsed() > GOOGLE_WAIT {
                close(&store);
                return Err(signed_out("Sign-in was cancelled"));
            }
            if store.snapshot().tab(tab.as_str()).is_none() {
                return Err(signed_out("Sign-in was cancelled"));
            }
            match listener.accept() {
                Ok((stream, _)) if answering.load(Ordering::Acquire) >= REQUESTS_AT_ONCE => {
                    if let Some(callback) = answer_google_request(stream, &state) {
                        break callback;
                    }
                }
                Ok((stream, _)) => {
                    answering.fetch_add(1, Ordering::AcqRel);
                    let (state, replied, done) =
                        (Arc::clone(&state), replied.clone(), Arc::clone(&answering));
                    let spawned = crate::counted::thread_under(
                        "google-sign-in-reply",
                        crate::counted::token(),
                        move || {
                            if let Some(callback) = answer_google_request(stream, &state) {
                                let _ = replied.send(callback);
                            }
                            done.fetch_sub(1, Ordering::AcqRel);
                        },
                    );
                    if spawned.is_err() {
                        answering.fetch_sub(1, Ordering::AcqRel);
                    }
                    if let Ok(callback) = replies.try_recv() {
                        break callback;
                    }
                    continue;
                }
                Err(problem) if problem.kind() == ErrorKind::WouldBlock => {}
                Err(problem) => {
                    if !std::mem::replace(&mut accept_failed, true) {
                        log::warn!("Google's sign-in reply couldn't be accepted: {problem}");
                    }
                }
            }
            if let Ok(callback) = replies.recv_timeout(ACCEPT_POLL) {
                break callback;
            }
        };
        drop(listener);
        drop(one_sign_in);
        close(&store);
        ardia_telemetry::counts::count("live_google_sign_in_replies");
        if cancel.load(Ordering::Relaxed) {
            return Err(signed_out("Cancelled"));
        }
        self.exchange_google_code(client_id, client_secret, &callback?, &verifier, cancel)
    }

    fn exchange_google_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        verifier: &str,
        cancel: &AtomicBool,
    ) -> Result<(), LiveError> {
        let net = self.net()?;
        let body = form(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", GOOGLE_REDIRECT),
        ]);
        let (json, _) = net.request(
            "POST",
            &self.endpoints.google_token(),
            &[(
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            )],
            Some(body.into_bytes()),
        )?;
        let refresh = json
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(|| signed_out("Google didn't return a refresh token"))?;
        let access = json
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let expires_in = json
            .get("expires_in")
            .and_then(Value::as_i64)
            .unwrap_or(3600);
        let tokens = GoogleTokens {
            access_token: access.clone(),
            refresh_token: refresh.to_owned(),
            expires_at: now_ms() + expires_in * 1000,
            client_secret: client_secret.to_owned(),
        };
        let about = net
            .request(
                "GET",
                &format!("{}/about?fields=user", self.endpoints.drive()),
                &[("Authorization", bearer(&access))],
                None,
            )
            .ok()
            .map(|(json, _)| json);
        let user = |key: &str| {
            about
                .as_ref()
                .and_then(|a| a.pointer(&format!("/user/{key}")))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let login = user("emailAddress").unwrap_or_else(|| "Google Drive".into());
        let linked = account(login, user("displayName"), user("photoLink"), now_ms());
        if cancel.load(Ordering::Acquire) {
            return Err(signed_out("Cancelled"));
        }
        if !self.store_account_secret(LiveSourceId::Gdrive, &stored_google_tokens(&tokens)) {
            return Err(LiveError::new(
                LiveErrorKind::Other,
                "The Keychain didn't save the sign-in",
            ));
        }
        self.update(true, |s| {
            s.config.google_client_id = client_id.to_owned();
            s.set_account(LiveSourceId::Gdrive, Some(linked));
        });
        self.mark_accounts_changed(LiveSourceId::Gdrive);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn pkce_challenges_match_rfc_7636() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn redirect_queries_are_read_like_the_old_flow() {
        let params = query_of("http://127.0.0.1:53682/ardia-oauth?state=ab&code=4%2F0A+x#frag");
        assert_eq!(param(&params, "state"), Some("ab"));
        assert_eq!(param(&params, "code"), Some("4/0A x"));
        assert_eq!(param(&params, "missing"), None);
    }

    #[test]
    fn hostile_requests_never_reach_the_token_exchange() {
        let state = "0123456789abcdef0123456789abcdef";
        let exchanged = |head: &str| {
            google_callback_of(head.as_bytes())
                .and_then(|target| google_code_of(target, state))
                .and_then(Result::ok)
        };
        assert_eq!(
            exchanged(&format!(
                "GET /ardia-oauth?state={state}&code=4%2Fgood HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
            )),
            Some("4/good".to_owned())
        );
        for raw in crate::control_ops::tests::shared_hostile_raw() {
            let value = encode(&raw);
            for head in [
                format!("GET /ardia-oauth?state={value}&code=4/x HTTP/1.1\r\n\r\n"),
                format!("GET /ardia-oauth?state={state}&state={value}&code=4/x HTTP/1.1\r\n\r\n"),
                format!("GET /ardia-oauth?state={state}&code=4/x&code={value} HTTP/1.1\r\n\r\n"),
                format!("GET /ardia-oauth/{value}?state={state}&code=4/x HTTP/1.1\r\n\r\n"),
                format!("GET /ardia-oauth?state={state}&code=4/x HTTP/{value}\r\n\r\n"),
                format!("{raw} /ardia-oauth?state={state}&code=4/x HTTP/1.1\r\n\r\n"),
                format!("GET {raw} HTTP/1.1\r\n\r\n"),
                format!("GET /ardia-oauth?state={state}&code=4/x HTTP/1.1\r{value}\r\n\r\n"),
                format!("GET /ardia-oauth?state={state}&code=4/x HTTP/1.1\n{value}\r\n\r\n"),
            ] {
                assert_eq!(exchanged(&head), None, "{head:?}");
            }
        }
    }

    #[test]
    fn device_replies_are_understood() {
        let start = device_start_of(&json!({
            "device_code": "d", "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900, "interval": 5
        }))
        .expect("start");
        assert_eq!(start.user_code, "ABCD-1234");
        assert!(matches!(
            device_poll_of(&json!({"error": "authorization_pending"}), 5, "cid", 1_000),
            DevicePoll::Wait
        ));
        assert!(matches!(
            device_poll_of(&json!({"error": "slow_down"}), 5, "cid", 1_000),
            DevicePoll::SlowDown(10)
        ));
        assert!(matches!(
            device_poll_of(&json!({"error": "access_denied"}), 5, "cid", 1_000),
            DevicePoll::Failed("Access was denied")
        ));
        assert!(matches!(
            device_poll_of(
                &json!({"access_token": "t", "refresh_token": "r", "expires_in": 60}),
                5,
                "cid",
                1_000
            ),
            DevicePoll::Token(ref t)
                if t.access_token == "t"
                    && t.refresh_token.as_deref() == Some("r")
                    && t.expires_at == Some(61_000)
                    && t.client_id.as_deref() == Some("cid")
        ));
        assert_eq!(random_hex(64).len(), 64);
    }
}
