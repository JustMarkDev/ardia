use std::time::Duration;

use super::client_builder;
use super::fetch::describe;
use crate::net::redirects::Refused;
use crate::net::tests::server::{Server, done, redirect, serve};

fn post(server: &Server) -> Result<String, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = client_builder(Duration::from_secs(10))
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    runtime.block_on(async {
        let sent = client
            .post(format!("{}/start", server.base))
            .body("payload")
            .send()
            .await
            .map_err(|error| describe(&error))?;
        sent.text().await.map_err(|error| describe(&error))
    })
}

fn start(tls: bool, location: &str) -> Server {
    serve(tls, vec![("/start", redirect(307, location))])
}

#[test]
fn plugin_requests_never_drop_from_https_to_http() {
    let plain = serve(false, vec![("/end", done())]);
    let end = format!("{}/end", plain.base);
    let middle = serve(true, vec![("/down", redirect(307, &end))]);
    let down = format!("{}/down", middle.base);
    for server in [start(true, &end), start(true, &down), start(false, &down)] {
        assert_eq!(post(&server), Err(Refused::Downgrade.to_string()));
    }
    assert_eq!(middle.requests().len(), 2);
    assert_eq!(plain.requests(), Vec::<String>::new());
}

#[test]
fn plugin_requests_still_follow_every_other_web_redirect() {
    for (from, to) in [(false, false), (false, true), (true, true)] {
        let end = serve(to, vec![("/end", done())]);
        let server = start(from, &format!("{}/end", end.base));
        assert_eq!(post(&server), Ok("done".to_owned()));
        assert!(end.requests()[0].ends_with("payload"));
    }
}

#[test]
fn plugin_requests_stop_on_loops_and_other_schemes() {
    let looping = start(false, "/start");
    assert_eq!(post(&looping), Err(Refused::TooMany.to_string()));
    let elsewhere = start(false, "ftp://127.0.0.1/file");
    assert_eq!(post(&elsewhere), Err(Refused::Scheme.to_string()));
}
