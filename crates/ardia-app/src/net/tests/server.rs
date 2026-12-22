use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use parking_lot::Mutex;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

const TEST_CERTIFICATE: &str = "MIIBSjCB8qADAgECAhQ3wWKsJZVUj2a0ylWLAfRKdedtSzAKBggqhkjOPQQDAjAVMRMwEQYDVQQDDAphcmRpYS10ZXN0MCAXDTI2MTIyMjAxMjc0M1oYDzIxMjYxMTI4MDEyNzQzWjAVMRMwEQYDVQQDDAphcmRpYS10ZXN0MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE4r08jnF2ynxoA9MA3qHezhzmYRalJJHq4qEDaifHhsUTuwY3WovWly/DTH8t9Tt4D4YA80sSHGSNwq1+OOtCtqMeMBwwGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0cAMEQCIAtkNy6OPJc5BS9BWH3m/xRBqoYIyKjj5jGjO9sijvHmAiAZ8FmWFkxVvXbl5Xl9jQHpA/ZRvIuGRrLCtfAGk852mw==";
const TEST_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg0ijeOhOuoVJy+oU90y73emMKOZP1t08NOdhHzAO/WYmhRANCAATivTyOcXbKfGgD0wDeod7OHOZhFqUkkerioQNqJ8eGxRO7Bjdai9aXL8NMfy31O3gPhgDzSxIcZI3CrX4460K2";

pub struct Server {
    pub base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().clone()
    }
}

pub fn redirect(status: u16, location: &str) -> String {
    format!(
        "HTTP/1.1 {status} Moved\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

pub fn done() -> String {
    "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndone".to_owned()
}

fn tls_config() -> Arc<rustls::ServerConfig> {
    let der = |text: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .unwrap()
    };
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![CertificateDer::from(der(TEST_CERTIFICATE))],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der(TEST_KEY))),
    )
    .unwrap();
    Arc::new(config)
}

fn read_request(stream: &mut impl Read) -> String {
    let mut got = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let text = String::from_utf8_lossy(&got).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .filter_map(|line| line.split_once(": "))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.parse().ok())
                .unwrap_or(0);
            if body.len() >= length {
                return text;
            }
        }
        match stream.read(&mut chunk) {
            Ok(read) if read > 0 => got.extend_from_slice(&chunk[..read]),
            _ => return text,
        }
    }
}

fn answer(mut stream: impl Read + Write, seen: &Mutex<Vec<String>>, routes: &[(&str, String)]) {
    let request = read_request(&mut stream);
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    seen.lock().push(request);
    if let Some((_, reply)) = routes.iter().find(|(route, _)| *route == path) {
        let _ = stream.write_all(reply.as_bytes());
        let _ = stream.flush();
    }
}

pub fn serve(tls: bool, routes: Vec<(&'static str, String)>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scheme = if tls { "https" } else { "http" };
    let base = format!("{scheme}://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    let config = tls.then(tls_config);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            match &config {
                Some(config) => {
                    let connection = rustls::ServerConnection::new(Arc::clone(config)).unwrap();
                    let stream = rustls::StreamOwned::new(connection, stream);
                    answer(stream, &seen, &routes);
                }
                None => answer(stream, &seen, &routes),
            }
        }
    });
    Server { base, requests }
}
