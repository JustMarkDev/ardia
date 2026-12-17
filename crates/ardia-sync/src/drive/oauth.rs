use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use super::{
    Backoff, Entry, METADATA_LIMIT, Problem, accept_blocking_stream, endpoint, http, valid_id,
};

const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const AUTH: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CLIENT_ID: Option<&str> = option_env!("ARDIA_GOOGLE_DRIVE_MAC_CLIENT_ID");
const CLIENT_SECRET: Option<&str> = option_env!("ARDIA_GOOGLE_DRIVE_MAC_CLIENT_SECRET");
const ACCESS_TIMEOUT: Duration = Duration::from_secs(12);
const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
const REDIRECT_IO_TIMEOUT: Duration = Duration::from_millis(350);

pub(crate) fn configured() -> bool {
    ardia_state::sync_api::google_drive_offered()
}

type Registry = Mutex<BTreeMap<(String, String), Arc<Credentials>>>;
static SESSIONS: LazyLock<Registry> = LazyLock::new(Registry::default);

pub(crate) trait RefreshTokenStore: Send + Sync {
    fn load(&self, service: &str, account: &str) -> Option<Zeroizing<Vec<u8>>>;
    fn save(&self, service: &str, account: &str, value: &[u8]) -> bool;
    fn delete(&self, service: &str, account: &str) -> bool;
}

struct PlatformRefreshTokenStore;

#[cfg(target_os = "macos")]
impl RefreshTokenStore for PlatformRefreshTokenStore {
    fn load(&self, service: &str, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        security_framework::passwords::get_generic_password(service, account)
            .ok()
            .map(Zeroizing::new)
    }

    fn save(&self, service: &str, account: &str, value: &[u8]) -> bool {
        security_framework::passwords::set_generic_password(service, account, value).is_ok()
    }

    fn delete(&self, service: &str, account: &str) -> bool {
        match security_framework::passwords::delete_generic_password(service, account) {
            Ok(()) => true,
            Err(error) => error.code() == -25300,
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl RefreshTokenStore for PlatformRefreshTokenStore {
    fn load(&self, _: &str, _: &str) -> Option<Zeroizing<Vec<u8>>> {
        None
    }

    fn save(&self, _: &str, _: &str, _: &[u8]) -> bool {
        false
    }

    fn delete(&self, _: &str, _: &str) -> bool {
        false
    }
}

pub(super) fn service_for_directory(directory: &Path) -> String {
    let hash = Sha256::digest(directory.as_os_str().as_encoded_bytes());
    format!("Ardia Sync Google Drive {hash:x}")
}

pub(crate) struct Credentials {
    service: String,
    account: String,
    tokens: Arc<dyn RefreshTokenStore>,
    custom_tokens: bool,
    state: Mutex<State>,
    pub(super) backoff: Mutex<Backoff>,
    pub(super) last_read: Mutex<BTreeMap<String, String>>,
    pub(super) waiting_scopes: Mutex<VecDeque<String>>,
    pub(super) rejected_copies: Mutex<HashMap<Entry, Instant>>,
}

#[derive(Default)]
struct State {
    token: Option<AccessToken>,
    reconnect: bool,
    first_401: bool,
}

struct AccessToken {
    value: Zeroizing<String>,
    until: Instant,
}

impl Credentials {
    pub fn for_directory(directory: &Path, account: &str) -> Arc<Self> {
        let service = service_for_directory(directory);
        let key = (service.clone(), account.to_owned());
        SESSIONS
            .lock()
            .entry(key)
            .or_insert_with(|| {
                Arc::new(Self {
                    service,
                    account: account.to_owned(),
                    tokens: Arc::new(PlatformRefreshTokenStore),
                    custom_tokens: false,
                    state: Mutex::default(),
                    backoff: Mutex::default(),
                    last_read: Mutex::default(),
                    waiting_scopes: Mutex::default(),
                    rejected_copies: Mutex::default(),
                })
            })
            .clone()
    }

    #[cfg(test)]
    pub(super) fn with_store(
        directory: &Path,
        account: &str,
        tokens: Arc<dyn RefreshTokenStore>,
    ) -> Arc<Self> {
        Arc::new(Self {
            service: service_for_directory(directory),
            account: account.to_owned(),
            tokens,
            custom_tokens: true,
            state: Mutex::default(),
            backoff: Mutex::default(),
            last_read: Mutex::default(),
            waiting_scopes: Mutex::default(),
            rejected_copies: Mutex::default(),
        })
    }

    pub fn needs_access(&self) -> bool {
        (!self.custom_tokens && !configured()) || self.state.lock().reconnect
    }

    pub fn authorize(
        directory: &Path,
        expected: Option<&str>,
        open: impl FnOnce(&str),
    ) -> Result<Grant, String> {
        if !configured() {
            return Err("Google Drive sign-in isn’t configured in this build.".into());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|_| "Google Drive sign-in couldn’t open a local connection.")?;
        let port = listener
            .local_addr()
            .map_err(|_| "Google Drive sign-in couldn’t open a local connection.")?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|_| "Google Drive sign-in couldn’t open a local connection.")?;
        let state = uuid::Uuid::new_v4().simple().to_string();
        let verifier = Zeroizing::new(format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ));
        let redirect = format!("http://127.0.0.1:{port}/ardia-drive");
        let challenge = crate::oauth::pkce_challenge(&verifier);
        let mut consent = Url::parse(AUTH).expect("Google authorization endpoint");
        consent.query_pairs_mut().extend_pairs([
            ("client_id", CLIENT_ID.unwrap_or_default()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent select_account"),
        ]);
        open(consent.as_str());
        let code = receive(&listener, port, &state, AUTH_TIMEOUT)?;
        let at = Instant::now() + ACCESS_TIMEOUT;
        let tokens = exchange(
            at,
            &[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", &redirect),
                ("code_verifier", &verifier),
            ],
            true,
        )
        .map_err(|problem| problem.to_string())?;
        let account =
            read_account(at, &tokens.access_token).map_err(|problem| problem.to_string())?;
        if expected.is_some_and(|expected| account != expected) {
            return Err("Choose the Google account you originally used for sync.".into());
        }
        let token = tokens.access();
        let refresh = tokens.refresh_token.filter(|refresh| valid_token(refresh)).ok_or("Google didn’t return permission to sync in the background. Reconnect Google Drive and try again.")?;
        let session = Self::for_directory(directory, &account);
        Ok(Grant {
            session,
            token,
            refresh: Zeroizing::new(refresh),
            account,
        })
    }

    pub fn token(&self, at: Instant) -> Result<Zeroizing<String>, Problem> {
        #[cfg(test)]
        if super::tests::active() && !self.custom_tokens {
            return self.token_from(
                at,
                || Some(Zeroizing::new(b"refresh-test".to_vec())),
                |_| true,
            );
        }
        if !self.custom_tokens && !configured() {
            return Err(Problem::Access);
        }
        self.token_from(
            at,
            || self.tokens.load(&self.service, &self.account),
            |bytes| self.tokens.save(&self.service, &self.account, bytes),
        )
    }

    fn token_from(
        &self,
        at: Instant,
        load: impl FnOnce() -> Option<Zeroizing<Vec<u8>>>,
        store: impl FnOnce(&[u8]) -> bool,
    ) -> Result<Zeroizing<String>, Problem> {
        let mut state = self.state.lock();
        if state.reconnect {
            return Err(Problem::Access);
        }
        if let Some(token) = state
            .token
            .as_ref()
            .filter(|token| token.until > Instant::now())
        {
            return Ok(token.value.clone());
        }
        let loaded = load()
            .and_then(|bytes| valid_token(std::str::from_utf8(&bytes).ok()?).then_some(bytes));
        let outcome = (|| {
            let refresh = loaded
                .as_ref()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .ok_or(Problem::Access)?;
            let tokens = exchange(
                at,
                &[("grant_type", "refresh_token"), ("refresh_token", refresh)],
                false,
            )?;
            let actual = read_account(at, &tokens.access_token)?;
            if self.account != actual {
                return Err(Problem::Access);
            }
            if let Some(rotated) = tokens.refresh_token.as_ref()
                && (!valid_token(rotated) || !store(rotated.as_bytes()))
            {
                return Err(Problem::Access);
            }
            Ok(tokens.access())
        })();
        match outcome {
            Ok(token) => {
                let value = token.value.clone();
                state.token = Some(token);
                Ok(value)
            }
            Err(Problem::Access) => {
                Self::lost(&mut state);
                Err(Problem::Access)
            }
            Err(problem) => Err(problem),
        }
    }

    pub fn refused(&self, status: StatusCode, token: &str) {
        let mut state = self.state.lock();
        if state
            .token
            .as_ref()
            .is_none_or(|current| current.value.as_str() != token)
        {
            return;
        }
        state.token = None;
        if status == StatusCode::UNAUTHORIZED && !state.first_401 {
            state.first_401 = true;
        } else {
            Self::lost(&mut state);
        }
    }

    fn lost(state: &mut State) {
        if !state.reconnect {
            ardia_telemetry::counts::count("sync_drive_access_lost");
        }
        state.reconnect = true;
    }

    pub fn forget(&self) -> bool {
        *self.state.lock() = State::default();
        *self.backoff.lock() = Backoff::default();
        self.tokens.delete(&self.service, &self.account)
    }
}

pub(crate) struct Grant {
    session: Arc<Credentials>,
    token: AccessToken,
    refresh: Zeroizing<String>,
    pub account: String,
}

impl Grant {
    pub fn save(self) -> Result<(), String> {
        let mut state = self.session.state.lock();
        if !self.session.tokens.save(
            &self.session.service,
            &self.account,
            self.refresh.as_bytes(),
        ) {
            return Err("Ardia couldn’t save Google Drive access in Keychain.".into());
        }
        *state = State {
            token: Some(self.token),
            ..State::default()
        };
        *self.session.backoff.lock() = Backoff::default();
        Ok(())
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
    scope: Option<String>,
    token_type: String,
}

impl Tokens {
    fn access(&self) -> AccessToken {
        let seconds = self.expires_in.saturating_sub(30).min(86_400);
        AccessToken {
            value: Zeroizing::new(self.access_token.clone()),
            until: Instant::now() + Duration::from_secs(seconds),
        }
    }
}

fn valid_token(token: &str) -> bool {
    (1..=8192).contains(&token.len()) && token.bytes().all(|byte| (b'!'..=b'~').contains(&byte))
}

fn exchange(at: Instant, fields: &[(&str, &str)], require_scope: bool) -> Result<Tokens, Problem> {
    let mut form = fields.to_vec();
    let clients = (CLIENT_ID, CLIENT_SECRET);
    #[cfg(test)]
    let clients = if super::tests::active() {
        (Some("client-test"), Some("secret-test"))
    } else {
        clients
    };
    form.extend([
        ("client_id", clients.0.ok_or(Problem::Access)?),
        ("client_secret", clients.1.ok_or(Problem::Access)?),
    ]);
    let request = crate::oauth::form(&form);
    let response = http(
        at,
        Method::POST,
        Url::parse(TOKEN).expect("Google token endpoint"),
        &[("content-type", "application/x-www-form-urlencoded")],
        Some(request.into_bytes()),
        METADATA_LIMIT,
        false,
    )?;
    if response.status == StatusCode::UNAUTHORIZED
        || response.status == StatusCode::FORBIDDEN
        || response.status == StatusCode::BAD_REQUEST
            && response
                .json()
                .ok()
                .and_then(|reply| {
                    reply
                        .get("error")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .is_some_and(|error| {
                    matches!(
                        error.as_str(),
                        "invalid_grant" | "invalid_client" | "access_denied"
                    )
                })
    {
        return Err(Problem::Access);
    }
    if !response.status.is_success() {
        return Err(Problem::Unavailable);
    }
    let tokens: Tokens = serde_json::from_slice(&response.body).map_err(|_| Problem::Invalid)?;
    if !valid_token(&tokens.access_token)
        || !tokens.token_type.eq_ignore_ascii_case("bearer")
        || tokens.scope.as_ref().map_or(require_scope, |scope| {
            !scope.split_whitespace().any(|scope| scope == SCOPE)
        })
    {
        return Err(Problem::Access);
    }
    Ok(tokens)
}

fn read_account(at: Instant, token: &str) -> Result<String, Problem> {
    let bearer = format!("Bearer {token}");
    let response = http(
        at,
        Method::GET,
        endpoint("drive/v3/about", &[("fields", "user(permissionId)")]),
        &[("authorization", &bearer)],
        None,
        METADATA_LIMIT,
        false,
    )?;
    if response.status == StatusCode::FORBIDDEN
        && super::has_reason(
            &response,
            &[
                "storageQuotaExceeded",
                "dailyLimitExceeded",
                "activeItemCreationLimitExceeded",
            ],
        )
    {
        return Err(Problem::Quota);
    }
    if response.status == StatusCode::UNAUTHORIZED
        || response.status == StatusCode::FORBIDDEN && !super::is_rate_limit(&response)
    {
        return Err(Problem::Access);
    }
    if !response.status.is_success() {
        return Err(Problem::Unavailable);
    }
    let value = response.json()?;
    value
        .pointer("/user/permissionId")
        .and_then(serde_json::Value::as_str)
        .filter(|id| valid_id(id))
        .map(str::to_owned)
        .ok_or(Problem::Invalid)
}

fn receive(
    listener: &TcpListener,
    port: u16,
    state: &str,
    timeout: Duration,
) -> Result<Zeroizing<String>, String> {
    use std::io::Write as _;
    let at = Instant::now() + timeout;
    while Instant::now() < at {
        let mut stream = match accept_blocking_stream(listener) {
            Ok(stream) => stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            Err(_) => return Err("Google Drive sign-in couldn’t receive a response.".into()),
        };
        if ready_for_redirect(&stream).is_err() {
            continue;
        }
        if let Some(result) = callback(&mut stream, port, state) {
            let message = if result.is_ok() {
                "Return to Ardia to finish Google Drive setup."
            } else {
                "Google Drive sign-in was cancelled."
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{message}",
                message.len()
            );
            return result;
        }
        let _ = stream.write_all(
            b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        );
    }
    Err("Google Drive sign-in timed out. Try again.".into())
}

fn ready_for_redirect(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(REDIRECT_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(REDIRECT_IO_TIMEOUT))
}

fn callback(
    stream: &mut TcpStream,
    port: u16,
    state: &str,
) -> Option<Result<Zeroizing<String>, String>> {
    use std::io::Read as _;
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut input = Zeroizing::new(Vec::new());
    let mut buffer = [0; 1024];
    while !input.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || input.len() >= 8192 {
            return None;
        }
        stream.set_read_timeout(Some(remaining)).ok()?;
        let count = stream.read(&mut buffer).ok()?;
        if count == 0 {
            return None;
        }
        input.extend_from_slice(&buffer[..count]);
    }
    let request = std::str::from_utf8(&input).ok()?;
    let mut lines = request.split("\r\n");
    let first = lines.next()?;
    let target = first.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?;
    let query = target.strip_prefix("/ardia-drive?")?;
    let host = format!("127.0.0.1:{port}");
    if !lines.take_while(|line| !line.is_empty()).any(|line| {
        line.split_once(':')
            .is_some_and(|(key, value)| key.eq_ignore_ascii_case("host") && value.trim() == host)
    }) {
        return None;
    }
    let mut received_state = None;
    let mut code = None;
    let mut denied = false;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" if received_state.is_none() => received_state = Some(value),
            "code" if code.is_none() && valid_token(&value) => {
                code = Some(Zeroizing::new(value.into_owned()))
            }
            "error" if !denied => denied = true,
            "state" | "code" | "error" => return None,
            _ => (),
        }
    }
    if received_state.as_deref() != Some(state) {
        return None;
    }
    Some(match (denied, code) {
        (false, Some(code)) => Ok(code),
        (true, None) => Err("Google Drive sign-in was cancelled.".into()),
        _ => return None,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[derive(Default)]
    pub(crate) struct MemoryRefreshTokenStore {
        entries: Mutex<BTreeMap<(String, String), Vec<u8>>>,
        fail_save: Mutex<bool>,
        fail_delete: Mutex<bool>,
    }

    impl MemoryRefreshTokenStore {
        pub(crate) fn set_fail_save(&self, fail: bool) {
            *self.fail_save.lock() = fail;
        }

        pub(crate) fn set_fail_delete(&self, fail: bool) {
            *self.fail_delete.lock() = fail;
        }

        pub(crate) fn snapshot(&self, service: &str, account: &str) -> Option<Vec<u8>> {
            self.entries
                .lock()
                .get(&(service.to_owned(), account.to_owned()))
                .cloned()
        }
    }

    impl RefreshTokenStore for MemoryRefreshTokenStore {
        fn load(&self, service: &str, account: &str) -> Option<Zeroizing<Vec<u8>>> {
            self.entries
                .lock()
                .get(&(service.to_owned(), account.to_owned()))
                .cloned()
                .map(Zeroizing::new)
        }

        fn save(&self, service: &str, account: &str, value: &[u8]) -> bool {
            if *self.fail_save.lock() {
                return false;
            }
            self.entries
                .lock()
                .insert((service.to_owned(), account.to_owned()), value.to_vec());
            true
        }

        fn delete(&self, service: &str, account: &str) -> bool {
            if *self.fail_delete.lock() {
                return false;
            }
            self.entries
                .lock()
                .remove(&(service.to_owned(), account.to_owned()));
            true
        }
    }

    #[test]
    fn callback_rejects_wrong_state_and_accepts_the_browser_redirect() {
        use std::io::{BufRead, BufReader, Write};

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let browser = std::thread::spawn(move || {
            for (state, status) in [("wrong", "400"), ("expected", "200")] {
                let mut stream = TcpStream::connect(address).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                write!(
                    stream,
                    "GET /ardia-drive?state={state}&code=a%2Bb HTTP/1.1\r\nHost: {address}\r\n\r\n"
                )
                .unwrap();
                let mut reply = String::new();
                BufReader::new(stream).read_line(&mut reply).unwrap();
                assert!(reply.starts_with(&format!("HTTP/1.1 {status} ")));
            }
        });
        assert_eq!(
            receive(
                &listener,
                address.port(),
                "expected",
                Duration::from_secs(3)
            )
            .unwrap()
            .as_str(),
            "a+b"
        );
        browser.join().unwrap();
    }

    #[test]
    fn a_redirect_accepted_from_the_polling_listener_reads_in_blocking_mode() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let _browser = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::yield_now();
                }
                Err(error) => panic!("the browser connection never arrived: {error}"),
            }
        };
        stream.set_nonblocking(true).unwrap();
        ready_for_redirect(&stream).unwrap();
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFL) };
            assert!(flags >= 0);
            assert_eq!(flags & libc::O_NONBLOCK, 0);
        }
        #[cfg(not(unix))]
        {
            use std::io::Read;
            let error = (&stream).read(&mut [0]).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        }
    }

    #[test]
    fn grant_save_and_forget_route_through_injected_refresh_store() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryRefreshTokenStore::default());
        let service = service_for_directory(directory.path());
        assert!(service.starts_with("Ardia Sync Google Drive "));
        let session = Credentials::with_store(directory.path(), "acct-1", store.clone());

        store.set_fail_save(true);
        let failed = Grant {
            session: session.clone(),
            token: AccessToken {
                value: Zeroizing::new("access-1".into()),
                until: Instant::now() + Duration::from_secs(300),
            },
            refresh: Zeroizing::new("refresh-1".into()),
            account: "acct-1".into(),
        };
        assert!(failed.save().is_err());
        assert_eq!(store.snapshot(&service, "acct-1"), None);

        store.set_fail_save(false);
        let grant = Grant {
            session: session.clone(),
            token: AccessToken {
                value: Zeroizing::new("access-1".into()),
                until: Instant::now() + Duration::from_secs(300),
            },
            refresh: Zeroizing::new("refresh-1".into()),
            account: "acct-1".into(),
        };
        grant.save().unwrap();
        assert_eq!(
            store.snapshot(&service, "acct-1").as_deref(),
            Some(b"refresh-1".as_slice())
        );
        assert_eq!(
            session
                .token(Instant::now() + Duration::from_secs(5))
                .unwrap()
                .as_str(),
            "access-1"
        );
        assert!(!session.needs_access());

        store.set_fail_delete(true);
        assert!(!session.forget());
        assert_eq!(
            store.snapshot(&service, "acct-1").as_deref(),
            Some(b"refresh-1".as_slice())
        );

        store.set_fail_delete(false);
        assert!(session.forget());
        assert_eq!(store.snapshot(&service, "acct-1"), None);
    }
}
