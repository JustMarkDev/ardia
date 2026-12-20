use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;

use super::bridge::{Bridge, MAX_CLIENTS, MAX_WAITING};
use super::bridge_shim;
use super::fake_engine::config;
use super::page_scripts_tests::run_node;

const UPGRADE: &str = "GET / HTTP/1.1\r\nHost: 127.0.0.1:4242\r\nOrigin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";

fn dial(port: u16) -> tungstenite::WebSocket<TcpStream> {
    let mut request = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "origin",
        format!("chrome-extension://{}", "a".repeat(32))
            .parse()
            .unwrap(),
    );
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    tungstenite::client::client_with_config(request, stream, None)
        .map(|(socket, _)| socket)
        .unwrap()
}

fn ready(socket: &mut tungstenite::WebSocket<TcpStream>, token: &str) -> bool {
    let auth = json!({ "type": "auth", "token": token, "pluginId": "p" });
    if socket.send(Message::text(auth.to_string())).is_err() {
        return false;
    }
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                return frame["type"] == "ready";
            }
            Ok(Message::Close(_)) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

#[test]
fn a_handshake_split_past_the_read_wait_still_connects() {
    let bridge = Bridge::start("p", Arc::new(|_| {})).unwrap();
    let config = bridge.config();
    let mut stream = TcpStream::connect(("127.0.0.1", config.port)).unwrap();
    let upgrade = UPGRADE.replace("4242", &config.port.to_string());
    let (head, tail) = upgrade.split_at(upgrade.len() / 2);
    stream.write_all(head.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(120));
    stream.write_all(tail.as_bytes()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut answer = [0u8; 12];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 101");
    assert!(bridge.close());
}

#[test]
fn silent_connections_never_keep_a_secret_holder_out() {
    let bridge = Bridge::start("p", Arc::new(|_| {})).unwrap();
    let config = bridge.config();
    let mut silent: Vec<TcpStream> = (0..MAX_WAITING + 4)
        .map(|_| TcpStream::connect(("127.0.0.1", config.port)).unwrap())
        .collect();
    let mut handshaken: Vec<_> = (0..MAX_CLIENTS * 2).map(|_| dial(config.port)).collect();
    let mut trusted = dial(config.port);
    assert!(
        ready(&mut trusted, &config.token),
        "the real extension connects"
    );
    let mut more: Vec<_> = (1..MAX_CLIENTS).map(|_| dial(config.port)).collect();
    assert!(more.iter_mut().all(|socket| ready(socket, &config.token)));
    let mut extra = dial(config.port);
    assert!(
        !ready(&mut extra, &config.token),
        "authenticated clients still stop at the cap"
    );
    assert_eq!(bridge.clients().len(), MAX_CLIENTS);
    silent.clear();
    handshaken.clear();
    assert!(bridge.close());
}

const SOCKET_RUN: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const source = fs.readFileSync(process.argv[1], "utf8");
const sockets = [];
class WebSocket { constructor() { this.sent = []; sockets.push(this); } send(text) { this.sent.push(JSON.parse(text)); } }
const timers = [];
let connect;
const chrome = { runtime: { id: "x", onConnect: { addListener(fn) { connect = fn; } } } };
const context = vm.createContext({ console, WebSocket, chrome, setTimeout: (run) => timers.push(run) });
vm.runInContext(source, context);
const bridge = context.ardiaPluginBridge;
const outcome = (promise) => promise.then((value) => ["resolved", value], (error) => ["rejected", error.message]);
const queuedBeforeReady = outcome(bridge.request("t", 1));
const first = sockets[0];
first.onopen();
first.onmessage({ data: JSON.stringify({ type: "ready" }) });
const sentAfterReady = outcome(bridge.request("t", 2));
first.onclose();
first.onmessage({ data: JSON.stringify({ type: "response", id: 1, ok: true, payload: "late" }) });
const flood = [];
for (let index = 0; index < 257; index += 1) flood.push(bridge.request("t", index));
const settled = flood.map(outcome);
const overflow = settled[256];
const dropped = settled[0];
timers.shift()();
sockets[1].onclose();
timers.shift()();
const port = () => {
  const p = {
    name: "ardia-plugin-bridge",
    replies: [],
    onDisconnect: { addListener(fn) { p.close = fn; } },
    onMessage: { addListener(fn) { p.post = fn; } },
    postMessage(frame) { p.replies.push([frame.id, frame.ok]); }
  };
  connect(p);
  return p;
};
const gone = port(), live = port();
for (let id = 0; id < 255; ++id) gone.post({type:"request", id, topic:"gone"});
live.post({type:"request", id:77, topic:"live"});
gone.close();
gone.post({type:"request", id:255, topic:"late"});
live.post({type:"request", id:78, topic:"live"});
const third = sockets[2];
third.onopen();
third.onmessage({ data: JSON.stringify({ type: "ready" }) });
const requests = third.sent.filter(frame => frame.type === "request");
for (const {id} of requests) third.onmessage({data: JSON.stringify({type:"response", id, ok:true})});
Promise.all([queuedBeforeReady, sentAfterReady, overflow, dropped]).then((results) => {
  process.stdout.write(JSON.stringify({results, topics: requests.map(frame => frame.topic), live: live.replies, gone: gone.replies}));
});
"#;

#[test]
fn bridge_requests_fail_when_the_socket_drops_or_the_queue_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("background.js");
    std::fs::write(&file, bridge_shim::background_js(&config())).unwrap();
    let report: Value = serde_json::from_str(&run_node(SOCKET_RUN, &[&file])).unwrap();
    let disconnected = json!(["rejected", "the plugin bridge disconnected"]);
    assert_eq!(report["results"][0], disconnected);
    assert_eq!(report["results"][1], disconnected);
    assert_eq!(
        report["results"][2],
        json!(["rejected", "the plugin bridge queue is full"])
    );
    assert_eq!(report["results"][3], disconnected);
    assert_eq!(report["topics"], json!(["live", "live"]));
    assert_eq!(report["live"], json!([[77, true], [78, true]]));
    assert_eq!(report["gone"], json!([]));
}

const GENERATIONS: &str = r#"
const vm = require("node:vm");
const fs = require("node:fs");
const peers = [], timers = [];
const content = process.argv[2] === "content";
class Peer {
  constructor() {
    this.frames = [];
    this.onDisconnect = {addListener: fn => this.onclose = fn};
    this.onMessage = {addListener: fn => this.onmessage = fn};
    peers.push(this);
  }
  send(text) { this.postMessage(JSON.parse(text)); }
  postMessage(frame) { this.frames.push(frame); }
  emit(frame) { this.onmessage(content ? frame : {data:JSON.stringify(frame)}); }
  ready() { if (!content) { this.onopen(); this.emit({type:"ready"}); } }
}
const chrome = {runtime: {id:"x", connect: () => new Peer(), onConnect: {addListener() {}}}};
const world = vm.createContext({console, chrome, WebSocket: Peer, setTimeout: fn => timers.push(fn)});
vm.runInContext(fs.readFileSync(process.argv[1], "utf8"), world);
const bridge = world.ardiaPluginBridge;
const request = () => bridge.request("t", null).then(x => x, e => e.message);
bridge.on("t", () => {});
const old = peers[0];
old.ready();
const outstanding = Array.from({length:257}, request);
const sent = old.frames.filter(f => f.type === "request").length;
old.onclose();
timers.shift()();
const current = peers[1];
current.ready();
const live = request();
const id = current.frames.at(-1).id;
const reply = payload => ({type:"response", id, ok:true, payload});
old.emit(reply("stale"));
old.onclose();
current.emit(reply("fresh"));
current.onclose();
Promise.all([...outstanding, live]).then(values => process.stdout.write(JSON.stringify({
  sent, disconnected: values.filter(x => x === "the plugin bridge disconnected").length,
  overflow: values[256], result: values[257], timers: timers.length
})));
"#;

#[test]
fn socket_and_port_disconnect_retire_only_their_own_bounded_requests() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bridge.js");
    for (kind, source) in [
        ("background", bridge_shim::background_js(&config())),
        ("content", bridge_shim::content_js("p", "scope")),
    ] {
        std::fs::write(&file, source).unwrap();
        let result = run_node(GENERATIONS, &[&file, Path::new(kind)]);
        assert!(!result.is_empty(), "{kind} stranded a request");
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({
                "sent": 256, "disconnected": 256, "overflow": "the plugin bridge queue is full",
                "result": "fresh", "timers": 1
            }),
            "{kind}"
        );
    }
}

#[test]
fn generated_scripts_agree_with_the_pending_table_for_all_short_traces() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bridge.js");
    let setup = GENERATIONS.split_once("const outstanding").unwrap().0;
    let run = format!(
        "{setup}{}",
        r#"
(async () => {
  const results = [];
  let peer = old, retired;
  for (let trace = 0; trace < 5 ** 5; ++trace) {
    let ops = trace, last;
    const outcomes = Array(5).fill(0);
    const close = () => {
      peer.onclose();
      retired = peer;
      timers.shift()();
      peer = peers.at(-1);
      peer.ready();
    };
    for (let i = 0; i < 5; ++i) {
      const reply = {type:"response", id:last, ok:true, payload:2};
      switch (ops % 5) {
        case 0: {
          const before = peer.frames.length;
          outcomes[i] = request().then(value => value === 2 ? 2 : value === "the plugin bridge queue is full" ? 1 : value === "the plugin bridge disconnected" ? 3 : -1);
          last = peer.frames.length > before ? peer.frames.at(-1).id : -1;
          break;
        }
        case 1: peer.emit(reply); break;
        case 2: close(); break;
        case 3: retired?.emit(reply); break;
        case 4: retired?.onclose(); break;
      }
      ops = Math.floor(ops / 5);
    }
    close();
    results.push(await Promise.all(outcomes));
  }
  process.stdout.write(JSON.stringify(results));
})();
"#
    );
    for (kind, source) in [
        ("background", bridge_shim::background_js(&config())),
        ("content", bridge_shim::content_js("p", "scope")),
    ] {
        std::fs::write(
            &file,
            source.replace("MAX_PENDING = 256", "MAX_PENDING = 2"),
        )
        .unwrap();
        let output = run_node(&run, &[&file, Path::new(kind)]);
        let traces: Vec<[u8; 5]> = serde_json::from_str(&output).unwrap();
        assert_eq!(traces.len(), 5usize.pow(5));
        for (trace, result) in traces.into_iter().enumerate() {
            assert_eq!(
                result,
                super::bridge_pending::outcomes(trace as u16),
                "{kind} trace {trace}"
            );
        }
    }
}
