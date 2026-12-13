use ardia_sync_relay::auth::{canonical_signing_input, now_ms, sha256_hex};
use ardia_sync_relay::config::RelayConfig;
use ardia_sync_relay::hub::ServerFrame;
use ardia_sync_relay::{bind_and_serve, build_state};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer, SigningKey};
use futures::StreamExt;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

struct TestDevice {
    id: String,
    key: SigningKey,
}

impl TestDevice {
    fn new(id: &str, seed: u8) -> Self {
        let mut bytes = [0u8; 32];
        bytes[0] = seed;
        bytes[31] = seed.wrapping_mul(17).wrapping_add(3);
        TestDevice {
            id: id.to_owned(),
            key: SigningKey::from_bytes(&bytes),
        }
    }

    fn pub_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.verifying_key().to_bytes())
    }

    fn sign(&self, method: &str, path: &str, ts: i64, body: &[u8]) -> String {
        let msg = canonical_signing_input(method, path, ts, &sha256_hex(body));
        URL_SAFE_NO_PAD.encode(self.key.sign(msg.as_bytes()).to_bytes())
    }

    #[allow(clippy::too_many_arguments)]
    async fn send(
        &self,
        client: &Client,
        base: &str,
        method: Method,
        path: &str,
        query: &str,
        body: Vec<u8>,
        extra: &[(&str, &str)],
    ) -> reqwest::Response {
        let ts = now_ms();
        let sig = self.sign(method.as_str(), path, ts, &body);
        let url = if query.is_empty() {
            format!("{base}{path}")
        } else {
            format!("{base}{path}?{query}")
        };
        let mut req = client
            .request(method, url)
            .header("x-ardia-device", &self.id)
            .header("x-ardia-timestamp", ts.to_string())
            .header("x-ardia-signature", sig);
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        req.body(body).send().await.unwrap()
    }
}

async fn start_test_relay(mut config: RelayConfig) -> (String, ardia_sync_relay::http::AppState) {
    config.port = 0;
    let state = build_state(config).await.unwrap();
    let (addr, _handle) = bind_and_serve(state.clone()).await.unwrap();
    (format!("http://{addr}"), state)
}

#[tokio::test]
async fn instant_ws_fanout_dedupe_seq_reused_compaction_and_revocation() {
    let (base, state) =
        start_test_relay(RelayConfig::for_tests("http://127.0.0.1:4321".to_owned())).await;
    let client = Client::new();

    let health = client.get(format!("{base}/healthz")).send().await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    let chain = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
    let scope = "bbbbbbbbbbbbbbbbbbbbbbbbbb";
    let mac_a = TestDevice::new("mac-a", 1);
    let mac_b = TestDevice::new("mac-b", 2);
    let recovery = TestDevice::new("recovery", 9);

    let bootstrap_body = serde_json::to_vec(&json!({
        "device_id": mac_a.id,
        "ed25519_pub": mac_a.pub_b64(),
        "recovery_pub": recovery.pub_b64(),
        "wrapped_cdk": "cdk-v1-wrapped"
    }))
    .unwrap();
    let resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/bootstrap"),
            "",
            bootstrap_body,
            &[],
        )
        .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    let pair_open_body = serde_json::to_vec(&json!({
        "chain_tag": chain,
        "opener_payload": "spake2-msg-a"
    }))
    .unwrap();
    let open_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            "/v1/pair/open",
            "",
            pair_open_body,
            &[],
        )
        .await;
    assert_eq!(open_resp.status(), StatusCode::CREATED);
    let open_json: Value = open_resp.json().await.unwrap();
    let slot_id = open_json["slot_id"].as_str().unwrap().to_owned();
    let code = open_json["code"].as_str().unwrap().to_owned();

    let join_resp = client
        .post(format!("{base}/v1/pair/join"))
        .json(&json!({
            "code": code,
            "device_name": "Mac B",
            "ed25519_pub": mac_b.pub_b64(),
            "joiner_payload": "spake2-msg-b"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(join_resp.status(), StatusCode::OK);
    let join_json: Value = join_resp.json().await.unwrap();
    assert_eq!(join_json["opener_payload"], "spake2-msg-a");

    let confirm_body = serde_json::to_vec(&json!({
        "chain_tag": chain,
        "new_device_id": mac_b.id,
        "confirm_bundle": "encrypted-cdk-for-b",
        "wrapped_cdk": "cdk-v1-b"
    }))
    .unwrap();
    let confirm_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/pair/{slot_id}/confirm"),
            "",
            confirm_body,
            &[],
        )
        .await;
    assert_eq!(confirm_resp.status(), StatusCode::OK);

    let poll_resp = client
        .get(format!("{base}/v1/pair/{slot_id}/poll?consume=true"))
        .send()
        .await
        .unwrap();
    assert_eq!(poll_resp.status(), StatusCode::OK);
    let poll_json: Value = poll_resp.json().await.unwrap();
    assert_eq!(poll_json["status"], "confirmed");
    assert_eq!(poll_json["chain_tag"], chain);
    assert_eq!(poll_json["confirm_bundle"], "encrypted-cdk-for-b");

    let ws_path = format!("/v1/chains/{chain}/stream");
    let ts = now_ms();
    let sig = mac_b.sign("GET", &ws_path, ts, &[]);
    let ws_url = format!(
        "{}?session_id=sess-b-1",
        format!("{base}{ws_path}").replacen("http://", "ws://", 1)
    );
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req
        .headers_mut()
        .insert("x-ardia-device", HeaderValue::from_str(&mac_b.id).unwrap());
    ws_req.headers_mut().insert(
        "x-ardia-timestamp",
        HeaderValue::from_str(&ts.to_string()).unwrap(),
    );
    ws_req
        .headers_mut()
        .insert("x-ardia-signature", HeaderValue::from_str(&sig).unwrap());
    let (mut ws_b, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

    let first_msg = ws_b.next().await.unwrap().unwrap().into_text().unwrap();
    let hello_frame: ServerFrame = serde_json::from_str(&first_msg).unwrap();
    assert!(matches!(
        hello_frame,
        ServerFrame::Hello {
            log_epoch: 1,
            key_epoch: 1,
            ..
        }
    ));

    let cloned_url = format!(
        "{}?session_id=sess-b-2",
        format!("{base}{ws_path}").replacen("http://", "ws://", 1)
    );
    let ts2 = now_ms();
    let sig2 = mac_b.sign("GET", &ws_path, ts2, &[]);
    let mut cloned_req = cloned_url.into_client_request().unwrap();
    cloned_req
        .headers_mut()
        .insert("x-ardia-device", HeaderValue::from_str(&mac_b.id).unwrap());
    cloned_req.headers_mut().insert(
        "x-ardia-timestamp",
        HeaderValue::from_str(&ts2.to_string()).unwrap(),
    );
    cloned_req
        .headers_mut()
        .insert("x-ardia-signature", HeaderValue::from_str(&sig2).unwrap());
    let cloned_err = tokio_tungstenite::connect_async(cloned_req)
        .await
        .unwrap_err();
    assert!(cloned_err.to_string().contains("409"));

    let payload = vec![b'N', b'N', b'S', b'1', 1, 2, 3, 4];
    let file_id = "cccccccccccccccccccccccccc";
    let push_path = format!("/v1/chains/{chain}/scopes/{scope}/ops");
    let started = Instant::now();
    let push_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            payload.clone(),
            &[
                ("x-ardia-file-id", file_id),
                ("x-ardia-client-seq", "1"),
                ("x-ardia-expected-prev-seq", "0"),
                ("x-ardia-sha256", &sha256_hex(&payload)),
            ],
        )
        .await;
    assert_eq!(push_resp.status(), StatusCode::CREATED);

    let delivered = tokio::time::timeout(Duration::from_secs(2), ws_b.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_millis(500));
    let op_frame: ServerFrame = serde_json::from_str(&delivered).unwrap();
    match op_frame {
        ServerFrame::Op {
            scope_tag,
            server_seq,
            file_id: fid,
            inline_b64,
            ..
        } => {
            assert_eq!(scope_tag, scope);
            assert_eq!(server_seq, 1);
            assert_eq!(fid, file_id);
            assert_eq!(STANDARD.decode(inline_b64.unwrap()).unwrap(), payload);
        }
        other => panic!("unexpected frame: {other:?}"),
    }

    let retry_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            payload.clone(),
            &[
                ("x-ardia-file-id", file_id),
                ("x-ardia-client-seq", "1"),
                ("x-ardia-sha256", &sha256_hex(&payload)),
            ],
        )
        .await;
    assert_eq!(retry_resp.status(), StatusCode::OK);
    let retry_json: Value = retry_resp.json().await.unwrap();
    assert_eq!(retry_json["already_have"], true);

    let diverged = vec![b'N', b'N', b'S', b'1', 9, 9, 9, 9];
    let reused_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            diverged.clone(),
            &[
                ("x-ardia-file-id", "dddddddddddddddddddddddddd"),
                ("x-ardia-client-seq", "1"),
                ("x-ardia-sha256", &sha256_hex(&diverged)),
            ],
        )
        .await;
    assert_eq!(reused_resp.status(), StatusCode::CONFLICT);
    let reused_json: Value = reused_resp.json().await.unwrap();
    assert_eq!(reused_json["error"], "seq_reused");
    assert_eq!(reused_json["highest_seq"], 1);

    let snap_bytes = vec![b'N', b'N', b'S', b'1', 42, 43, 44, 45];
    let compact_body = serde_json::to_vec(&json!({
        "expected_floor": 0,
        "new_floor": 1,
        "snapshot_file_id": "eeeeeeeeeeeeeeeeeeeeeeeeee",
        "cutoff_hlc": "000000100.0000.mac-a",
        "snapshot_b64": STANDARD.encode(&snap_bytes),
    }))
    .unwrap();
    let compact_resp = mac_a
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/scopes/{scope}/compact"),
            "",
            compact_body,
            &[],
        )
        .await;
    assert_eq!(compact_resp.status(), StatusCode::OK);

    let stale_push = mac_b
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            diverged.clone(),
            &[
                ("x-ardia-file-id", "ffffffffffffffffffffffffff"),
                ("x-ardia-client-seq", "1"),
                ("x-ardia-cursor-seq", "0"),
                ("x-ardia-sha256", &sha256_hex(&diverged)),
            ],
        )
        .await;
    assert_eq!(stale_push.status(), StatusCode::CONFLICT);
    let stale_json: Value = stale_push.json().await.unwrap();
    assert_eq!(stale_json["error"], "catch_up_required");
    assert_eq!(stale_json["floor_seq"], 1);
    assert_eq!(stale_json["snapshot_id"], "eeeeeeeeeeeeeeeeeeeeeeeeee");

    let snap_blob = mac_b
        .send(
            &client,
            &base,
            Method::GET,
            &format!("/v1/chains/{chain}/scopes/{scope}/blobs/eeeeeeeeeeeeeeeeeeeeeeeeee"),
            "",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(snap_blob.status(), StatusCode::OK);
    assert_eq!(
        snap_blob.bytes().await.unwrap().as_ref(),
        snap_bytes.as_slice()
    );

    let new_epoch = state.store.bump_log_epoch(chain).await.unwrap();
    assert_eq!(new_epoch, 2);
    let old_epoch_pull = mac_a
        .send(
            &client,
            &base,
            Method::GET,
            &push_path,
            "since=1&epoch=1",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(old_epoch_pull.status(), StatusCode::CONFLICT);
    let ep_json: Value = old_epoch_pull.json().await.unwrap();
    assert_eq!(ep_json["error"], "epoch_changed");
    assert_eq!(ep_json["log_epoch"], 2);

    let revoke_resp = mac_a
        .send(
            &client,
            &base,
            Method::DELETE,
            &format!("/v1/chains/{chain}/devices/{}", mac_b.id),
            "",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(revoke_resp.status(), StatusCode::OK);

    let mut saw_revoked = false;
    for _ in 0..4 {
        if let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(1), ws_b.next()).await
            && let Ok(text) = msg.into_text()
            && text.contains("revoked")
        {
            saw_revoked = true;
            break;
        }
    }
    assert!(saw_revoked);

    let after_revoke = mac_b
        .send(
            &client,
            &base,
            Method::GET,
            &format!("/v1/chains/{chain}/hello"),
            "",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn quota_enforced_with_413_and_recovery_root_re_enrolls_device() {
    let mut cfg = RelayConfig::for_tests("http://127.0.0.1:4321".to_owned());
    cfg.quota_bytes = 64;
    let (base, _state) = start_test_relay(cfg).await;
    let client = Client::new();
    let chain = "22222222222222222222222222";
    let scope = "33333333333333333333333333";
    let dev = TestDevice::new("mac-1", 11);
    let recovery = TestDevice::new("recovery", 12);

    let body = serde_json::to_vec(&json!({
        "device_id": dev.id,
        "ed25519_pub": dev.pub_b64(),
        "recovery_pub": recovery.pub_b64(),
    }))
    .unwrap();
    let r = dev
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/bootstrap"),
            "",
            body,
            &[],
        )
        .await;
    assert_eq!(r.status(), StatusCode::CREATED);

    let big = vec![7u8; 100];
    let r2 = dev
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/scopes/{scope}/ops"),
            "",
            big.clone(),
            &[
                ("x-ardia-file-id", "44444444444444444444444444"),
                ("x-ardia-client-seq", "1"),
                ("x-ardia-sha256", &sha256_hex(&big)),
            ],
        )
        .await;
    assert_eq!(r2.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let fresh = TestDevice::new("mac-fresh", 13);
    let rec_body = serde_json::to_vec(&json!({
        "device_id": fresh.id,
        "ed25519_pub": fresh.pub_b64(),
    }))
    .unwrap();
    let rec_resp = recovery
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/recover"),
            "",
            rec_body,
            &[],
        )
        .await;
    assert_eq!(rec_resp.status(), StatusCode::OK);

    let hello = fresh
        .send(
            &client,
            &base,
            Method::GET,
            &format!("/v1/chains/{chain}/hello"),
            "",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(hello.status(), StatusCode::OK);
}

#[tokio::test]
async fn pull_pages_stay_under_the_client_read_limit_and_still_list_every_op() {
    let cfg = RelayConfig::for_tests("http://127.0.0.1:4321".to_owned());
    let (base, _state) = start_test_relay(cfg).await;
    let client = Client::new();
    let chain = "55555555555555555555555555";
    let scope = "66666666666666666666666666";
    let dev = TestDevice::new("mac-1", 21);
    let recovery = TestDevice::new("recovery", 22);
    let body = serde_json::to_vec(&json!({
        "device_id": dev.id,
        "ed25519_pub": dev.pub_b64(),
        "recovery_pub": recovery.pub_b64(),
    }))
    .unwrap();
    let made = dev
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/bootstrap"),
            "",
            body,
            &[],
        )
        .await;
    assert_eq!(made.status(), StatusCode::CREATED);

    let pushed = 140usize;
    let ops_path = format!("/v1/chains/{chain}/scopes/{scope}/ops");
    for n in 1..=pushed {
        let bytes = vec![(n % 251) as u8; 64_000];
        let file_id = format!("{n:026}");
        let sent = dev
            .send(
                &client,
                &base,
                Method::POST,
                &ops_path,
                "",
                bytes.clone(),
                &[
                    ("x-ardia-file-id", &file_id),
                    ("x-ardia-client-seq", &n.to_string()),
                    ("x-ardia-sha256", &sha256_hex(&bytes)),
                ],
            )
            .await;
        assert_eq!(sent.status(), StatusCode::CREATED, "op {n}");
    }

    let desktop_read_limit = 8 * 1024 * 1024 + 256 * 1024;
    let mut since = 0i64;
    let mut listed = 0usize;
    let mut pages = 0usize;
    loop {
        let page = dev
            .send(
                &client,
                &base,
                Method::GET,
                &ops_path,
                &format!("since={since}&limit=200"),
                Vec::new(),
                &[],
            )
            .await;
        assert_eq!(page.status(), StatusCode::OK);
        let raw = page.bytes().await.unwrap();
        assert!(raw.len() <= desktop_read_limit, "{} byte page", raw.len());
        let reply: Value = serde_json::from_slice(&raw).unwrap();
        let ops = reply["ops"].as_array().unwrap();
        assert!(!ops.is_empty());
        for op in ops {
            let seq = op["server_seq"].as_i64().unwrap();
            assert_eq!(seq, since + 1);
            since = seq;
        }
        listed += ops.len();
        pages += 1;
        if !reply["has_more"].as_bool().unwrap() {
            break;
        }
    }
    assert_eq!(listed, pushed);
    assert!(pages > 1);
}

type FilerMap = std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

async fn start_mock_seaweed_filer() -> (String, FilerMap) {
    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::routing::get;

    let store: FilerMap =
        std::sync::Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new()));
    let app = Router::new()
        .route(
            "/{*key}",
            get(
                |Path(key): Path<String>, State(s): State<FilerMap>| async move {
                    match s.lock().get(&key).cloned() {
                        Some(bytes) => (StatusCode::OK, bytes),
                        None => (StatusCode::NOT_FOUND, Vec::new()),
                    }
                },
            )
            .put(
                |Path(key): Path<String>, State(s): State<FilerMap>, body: Bytes| async move {
                    s.lock().insert(key, body.to_vec());
                    StatusCode::CREATED
                },
            )
            .delete(
                |Path(key): Path<String>, State(s): State<FilerMap>| async move {
                    s.lock().remove(&key);
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(std::sync::Arc::clone(&store));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), store)
}

#[tokio::test]
async fn chaos_concurrent_write_storm_seaweed_spillover_and_cas_races() {
    let (filer_url, filer_store) = start_mock_seaweed_filer().await;
    let mut cfg = RelayConfig::for_tests("http://127.0.0.1:4321".to_owned());
    cfg.objects_url = Some(filer_url);
    cfg.inline_max_bytes = 1024;
    cfg.rate_limit_per_min = 10_000;
    let (base, _state) = start_test_relay(cfg).await;
    let client = Client::new();
    let chain = "55555555555555555555555555";
    let scope = "66666666666666666666666666";
    let recovery = TestDevice::new("recovery", 50);

    let devices: Vec<std::sync::Arc<TestDevice>> = (0..4u8)
        .map(|i| std::sync::Arc::new(TestDevice::new(&format!("dev-{i}"), 60 + i)))
        .collect();

    let boot = serde_json::to_vec(&json!({
        "device_id": devices[0].id,
        "ed25519_pub": devices[0].pub_b64(),
        "recovery_pub": recovery.pub_b64(),
    }))
    .unwrap();
    let r = devices[0]
        .send(
            &client,
            &base,
            Method::POST,
            &format!("/v1/chains/{chain}/bootstrap"),
            "",
            boot,
            &[],
        )
        .await;
    assert_eq!(r.status(), StatusCode::CREATED);

    for dev in &devices[1..] {
        let body = serde_json::to_vec(&json!({
            "device_id": dev.id,
            "ed25519_pub": dev.pub_b64(),
        }))
        .unwrap();
        let rec = recovery
            .send(
                &client,
                &base,
                Method::POST,
                &format!("/v1/chains/{chain}/recover"),
                "",
                body,
                &[],
            )
            .await;
        assert_eq!(rec.status(), StatusCode::OK);
    }

    let push_path = format!("/v1/chains/{chain}/scopes/{scope}/ops");
    let mut handles = Vec::new();
    for (dev_idx, dev) in devices.iter().enumerate() {
        let dev = std::sync::Arc::clone(dev);
        let client = client.clone();
        let base = base.clone();
        let push_path = push_path.clone();
        handles.push(tokio::spawn(async move {
            let mut seqs = Vec::new();
            for n in 1..=16usize {
                let large = n % 4 == 0;
                let mut payload = if large {
                    vec![(dev_idx as u8).wrapping_mul(19).wrapping_add(n as u8); 4096]
                } else {
                    vec![(dev_idx as u8).wrapping_add(n as u8); 128]
                };
                payload[0..4].copy_from_slice(b"NNS1");
                let fid = format!("f{dev_idx:01}x{n:02}aaaaaaaaaaaaaaaaaaaa");
                let sha = sha256_hex(&payload);
                let seq_str = n.to_string();
                let prev_str = (n - 1).to_string();
                let resp = dev
                    .send(
                        &client,
                        &base,
                        Method::POST,
                        &push_path,
                        "",
                        payload,
                        &[
                            ("x-ardia-file-id", &fid),
                            ("x-ardia-client-seq", &seq_str),
                            ("x-ardia-expected-prev-seq", &prev_str),
                            ("x-ardia-sha256", &sha),
                        ],
                    )
                    .await;
                assert_eq!(resp.status(), StatusCode::CREATED);
                let json: Value = resp.json().await.unwrap();
                seqs.push(json["server_seq"].as_i64().unwrap());
            }
            seqs
        }));
    }

    let mut all_seqs = Vec::new();
    for h in handles {
        all_seqs.extend(h.await.unwrap());
    }
    all_seqs.sort_unstable();
    let expected: Vec<i64> = (1..=64).collect();
    assert_eq!(all_seqs, expected);
    assert_eq!(filer_store.lock().len(), 16);

    let pull = devices[0]
        .send(
            &client,
            &base,
            Method::GET,
            &push_path,
            "since=0&limit=200",
            Vec::new(),
            &[],
        )
        .await;
    assert_eq!(pull.status(), StatusCode::OK);
    let pull_json: Value = pull.json().await.unwrap();
    let ops = pull_json["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 64);
    let mut spilled_count = 0usize;
    for op in ops {
        let size = op["size_bytes"].as_i64().unwrap();
        let fid = op["file_id"].as_str().unwrap();
        if size > 1024 {
            assert!(op["inline_b64"].is_null());
            let blob = devices[1]
                .send(
                    &client,
                    &base,
                    Method::GET,
                    &format!("/v1/chains/{chain}/scopes/{scope}/blobs/{fid}"),
                    "",
                    Vec::new(),
                    &[],
                )
                .await;
            assert_eq!(blob.status(), StatusCode::OK);
            let bytes = blob.bytes().await.unwrap();
            assert_eq!(bytes.len(), 4096);
            assert_eq!(sha256_hex(&bytes), op["sha256"].as_str().unwrap());
            spilled_count += 1;
        } else {
            assert!(op["inline_b64"].as_str().is_some());
        }
    }
    assert_eq!(spilled_count, 16);

    let bad_prev = devices[0]
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            b"NNS1badprev".to_vec(),
            &[
                ("x-ardia-file-id", "77777777777777777777777777"),
                ("x-ardia-client-seq", "17"),
                ("x-ardia-expected-prev-seq", "99"),
                ("x-ardia-sha256", &sha256_hex(b"NNS1badprev")),
            ],
        )
        .await;
    assert_eq!(bad_prev.status(), StatusCode::CONFLICT);

    let snap = vec![b'N', b'N', b'S', b'1', 77, 88, 99];
    let compact_ok = serde_json::to_vec(&json!({
        "expected_floor": 0,
        "new_floor": 64,
        "snapshot_file_id": "88888888888888888888888888",
        "cutoff_hlc": "000000999.0000.dev-0",
        "snapshot_b64": STANDARD.encode(&snap),
    }))
    .unwrap();
    let compact_path = format!("/v1/chains/{chain}/scopes/{scope}/compact");
    let (r_a, r_b) = tokio::join!(
        devices[0].send(
            &client,
            &base,
            Method::POST,
            &compact_path,
            "",
            compact_ok.clone(),
            &[],
        ),
        devices[1].send(
            &client,
            &base,
            Method::POST,
            &compact_path,
            "",
            compact_ok,
            &[],
        ),
    );
    let statuses = [r_a.status(), r_b.status()];
    assert!(statuses.contains(&StatusCode::OK));
    assert!(statuses.contains(&StatusCode::CONFLICT));
}

#[tokio::test]
async fn chaos_ws_replace_race_goaway_tamper_replay_and_rate_limits() {
    let mut cfg = RelayConfig::for_tests("http://127.0.0.1:4321".to_owned());
    cfg.rate_limit_per_min = 8;
    let (base, state) = start_test_relay(cfg).await;
    let client = Client::new();
    let chain = "aaaaaaaaaaaaaaaaaaaaaaaa22";
    let scope = "bbbbbbbbbbbbbbbbbbbbbbbb22";
    let dev_a = TestDevice::new("mac-a", 71);
    let dev_b = TestDevice::new("mac-b", 72);
    let recovery = TestDevice::new("recovery", 73);

    let boot = serde_json::to_vec(&json!({
        "device_id": dev_a.id,
        "ed25519_pub": dev_a.pub_b64(),
        "recovery_pub": recovery.pub_b64(),
    }))
    .unwrap();
    assert_eq!(
        dev_a
            .send(
                &client,
                &base,
                Method::POST,
                &format!("/v1/chains/{chain}/bootstrap"),
                "",
                boot,
                &[],
            )
            .await
            .status(),
        StatusCode::CREATED
    );
    let rec = serde_json::to_vec(&json!({
        "device_id": dev_b.id,
        "ed25519_pub": dev_b.pub_b64(),
    }))
    .unwrap();
    assert_eq!(
        recovery
            .send(
                &client,
                &base,
                Method::POST,
                &format!("/v1/chains/{chain}/recover"),
                "",
                rec,
                &[],
            )
            .await
            .status(),
        StatusCode::OK
    );

    let connect = |dev: &TestDevice, sess: &str, replace: bool| {
        let ws_path = format!("/v1/chains/{chain}/stream");
        let ts = now_ms();
        let sig = dev.sign("GET", &ws_path, ts, &[]);
        let ws_url = format!(
            "{}?session_id={sess}&replace={replace}",
            format!("{base}{ws_path}").replacen("http://", "ws://", 1)
        );
        let mut req = ws_url.into_client_request().unwrap();
        req.headers_mut()
            .insert("x-ardia-device", HeaderValue::from_str(&dev.id).unwrap());
        req.headers_mut().insert(
            "x-ardia-timestamp",
            HeaderValue::from_str(&ts.to_string()).unwrap(),
        );
        req.headers_mut()
            .insert("x-ardia-signature", HeaderValue::from_str(&sig).unwrap());
        req
    };

    let (mut ws_old, _) = tokio_tungstenite::connect_async(connect(&dev_b, "sess-same", true))
        .await
        .unwrap();
    let _ = ws_old.next().await.unwrap().unwrap();

    let (mut ws_new, _) = tokio_tungstenite::connect_async(connect(&dev_b, "sess-same", true))
        .await
        .unwrap();
    let _ = ws_new.next().await.unwrap().unwrap();

    drop(ws_old);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let payload = b"NNS1after-replace".to_vec();
    let push_path = format!("/v1/chains/{chain}/scopes/{scope}/ops");
    assert_eq!(
        dev_a
            .send(
                &client,
                &base,
                Method::POST,
                &push_path,
                "",
                payload.clone(),
                &[
                    ("x-ardia-file-id", "cccccccccccccccccccccccc22"),
                    ("x-ardia-client-seq", "1"),
                    ("x-ardia-sha256", &sha256_hex(&payload)),
                ],
            )
            .await
            .status(),
        StatusCode::CREATED
    );
    let delivered = tokio::time::timeout(Duration::from_secs(2), ws_new.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert!(delivered.contains("cccccccccccccccccccccccc22"));

    state.hub.broadcast_goaway();
    let goaway = tokio::time::timeout(Duration::from_secs(2), ws_new.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert!(goaway.contains("goaway"));

    let stale_ts = now_ms() - 10 * 60 * 1000;
    let hello_path = format!("/v1/chains/{chain}/hello");
    let stale_sig = dev_a.sign("GET", &hello_path, stale_ts, &[]);
    let stale_resp = client
        .get(format!("{base}{hello_path}"))
        .header("x-ardia-device", &dev_a.id)
        .header("x-ardia-timestamp", stale_ts.to_string())
        .header("x-ardia-signature", stale_sig)
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::UNAUTHORIZED);

    let bad_sha = dev_a
        .send(
            &client,
            &base,
            Method::POST,
            &push_path,
            "",
            b"NNS1tampered".to_vec(),
            &[
                ("x-ardia-file-id", "dddddddddddddddddddddddd22"),
                ("x-ardia-client-seq", "2"),
                ("x-ardia-sha256", &sha256_hex(b"different")),
            ],
        )
        .await;
    assert_eq!(bad_sha.status(), StatusCode::BAD_REQUEST);

    let mut hit_429 = false;
    for _ in 0..16 {
        let r = dev_a
            .send(
                &client,
                &base,
                Method::GET,
                &hello_path,
                "",
                Vec::new(),
                &[],
            )
            .await;
        if r.status() == StatusCode::TOO_MANY_REQUESTS {
            assert!(r.headers().contains_key("retry-after"));
            hit_429 = true;
            break;
        }
    }
    assert!(hit_429);
}
