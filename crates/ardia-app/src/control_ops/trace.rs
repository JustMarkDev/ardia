use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::source_maps::text;

pub const MAX_TRACE_EVENTS: usize = 1_000_000;
const MAX_URL: usize = 2048;
const NAVIGATION_SLACK_US: f64 = 1_000.0;
const MAX_LISTED: usize = 10;
const LONG_TASK_US: f64 = 50_000.0;
const SHIFT_GAP_US: f64 = 1_000_000.0;
const SHIFT_WINDOW_US: f64 = 5_000_000.0;
const CULPRIT_WINDOW_US: f64 = 500_000.0;

const LCP: (f64, f64) = (2500.0, 4000.0);
const FCP: (f64, f64) = (1800.0, 3000.0);
const TTFB: (f64, f64) = (800.0, 1800.0);
const TBT: (f64, f64) = (200.0, 600.0);
const INP: (f64, f64) = (200.0, 500.0);
const CLS: (f64, f64) = (0.1, 0.25);

pub fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

pub fn ms(us: f64) -> f64 {
    js_round(us / 100.0) / 10.0
}

fn round4(value: f64) -> f64 {
    js_round(value * 10_000.0) / 10_000.0
}

pub fn n(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn opt(value: Option<f64>) -> Value {
    value.map_or(Value::Null, n)
}

pub fn js_text(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value.and_then(Value::as_object).and_then(|f| f.get(key))
}

fn num(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn truthy(value: &Option<String>) -> bool {
    value.as_ref().is_some_and(|s| !s.is_empty())
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or_default()
}

fn http(url: &str) -> bool {
    let lower: String = url.chars().take(6).collect::<String>().to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

#[derive(Clone, Debug)]
pub struct Ev {
    name: String,
    ph: String,
    ts: f64,
    dur: f64,
    pid: f64,
    tid: f64,
    args: Value,
}

impl Ev {
    fn data(&self) -> Option<&Value> {
        self.args.get("data")
    }

    fn frame(&self) -> Option<String> {
        text(self.args.get("frame"), 256).or_else(|| text(field(self.data(), "frame"), 256))
    }
}

fn normalized(raw: &Value) -> Option<Ev> {
    let fields = raw.as_object()?;
    let name = text(fields.get("name"), 256).filter(|s| !s.is_empty())?;
    let ts = num(fields.get("ts"))?;
    Some(Ev {
        name,
        ph: text(fields.get("ph"), 4).unwrap_or_default(),
        ts,
        dur: num(fields.get("dur")).unwrap_or(0.0).max(0.0),
        pid: num(fields.get("pid")).unwrap_or(0.0),
        tid: num(fields.get("tid")).unwrap_or(0.0),
        args: fields
            .get("args")
            .filter(|a| a.is_object())
            .cloned()
            .unwrap_or_else(|| json!({})),
    })
}

pub fn trace_events_of(input: &Value) -> (Vec<Value>, bool) {
    let list = input
        .as_array()
        .or_else(|| input.get("traceEvents").and_then(Value::as_array));
    let list = list.map_or(&[][..], Vec::as_slice);
    if list.len() > MAX_TRACE_EVENTS {
        (list[..MAX_TRACE_EVENTS].to_vec(), true)
    } else {
        (list.to_vec(), false)
    }
}

#[derive(Clone, Debug)]
struct Row {
    request_id: String,
    url: String,
    priority: Option<String>,
    render_blocking: Option<String>,
    mime_type: Option<String>,
    status: Option<f64>,
    send_ts: f64,
    headers_end_ts: Option<f64>,
    finish_ts: Option<f64>,
    encoded_bytes: Option<f64>,
    failed: bool,
}

struct Navigation {
    ts: f64,
    url: String,
    navigation_id: Option<String>,
}

struct Model {
    events: Vec<Ev>,
    main_threads: HashSet<String>,
    main_frame: Option<String>,
    main_pid: Option<f64>,
    navigation: Option<Navigation>,
    origin: f64,
    end: f64,
    requests: Vec<Row>,
}

impl Model {
    fn request(&self, id: &str) -> Option<&Row> {
        self.requests.iter().find(|r| r.request_id == id)
    }
}

fn in_main_frame(ev: &Ev, main_frame: &Option<String>) -> bool {
    match main_frame {
        Some(frame) => ev.frame().as_ref() == Some(frame),
        None => {
            field(ev.data(), "isOutermostMainFrame") == Some(&Value::Bool(true))
                || field(ev.data(), "isLoadingMainFrame") == Some(&Value::Bool(true))
        }
    }
}

fn is_main_navigation(ev: &Ev, main_frame: &Option<String>) -> bool {
    let url = text(field(ev.data(), "documentLoaderURL"), MAX_URL);
    truthy(&url) && url.as_deref().is_some_and(http) && in_main_frame(ev, main_frame)
}

fn target_frames_of(events: &[Ev], main_frame: &Option<String>) -> HashSet<String> {
    let mut frames = HashSet::new();
    let Some(main) = main_frame else {
        return frames;
    };
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut link = |id: Option<String>, parent: Option<String>| {
        if let (Some(id), Some(parent)) = (
            id.filter(|s| !s.is_empty()),
            parent.filter(|s| !s.is_empty()),
        ) {
            let list = children.entry(parent).or_default();
            if !list.contains(&id) {
                list.push(id);
            }
        }
    };
    for ev in events {
        if ev.name == "TracingStartedInBrowser" {
            for frame in field(ev.data(), "frames")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                link(
                    text(field(Some(frame), "frame"), 256),
                    text(field(Some(frame), "parent"), 256),
                );
            }
        }
        if ev.name == "FrameCommittedInBrowser" {
            link(
                text(field(ev.data(), "frame"), 256),
                text(field(ev.data(), "parent"), 256),
            );
        }
    }
    let mut queue = vec![main.clone()];
    while let Some(frame) = queue.pop() {
        if !frames.insert(frame.clone()) {
            continue;
        }
        queue.extend(children.get(&frame).cloned().unwrap_or_default());
    }
    frames
}

fn requests_of(events: &[Ev], targets: &HashSet<String>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for ev in events {
        let data = ev.data();
        let Some(id) = text(field(data, "requestId"), 256).filter(|s| !s.is_empty()) else {
            continue;
        };
        if ev.name == "ResourceSendRequest" {
            let Some(url) = text(field(data, "url"), MAX_URL).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(&at) = index.get(&id) {
                rows[at].url = url;
                continue;
            }
            let frame = text(field(data, "frame"), 256);
            if !targets.is_empty() && !frame.as_ref().is_some_and(|f| targets.contains(f)) {
                continue;
            }
            index.insert(id.clone(), rows.len());
            rows.push(Row {
                request_id: id,
                url,
                priority: text(field(data, "priority"), 32),
                render_blocking: text(field(data, "renderBlocking"), 64),
                mime_type: None,
                status: None,
                send_ts: ev.ts,
                headers_end_ts: None,
                finish_ts: None,
                encoded_bytes: None,
                failed: false,
            });
            continue;
        }
        let Some(&at) = index.get(&id) else {
            continue;
        };
        let row = &mut rows[at];
        if ev.name == "ResourceReceiveResponse" {
            row.status = num(field(data, "statusCode"));
            row.mime_type = text(field(data, "mimeType"), 128);
            let timing = field(data, "timing");
            let request_time = num(field(timing, "requestTime"));
            let headers_end = num(field(timing, "receiveHeadersEnd"));
            row.headers_end_ts = Some(match (request_time, headers_end) {
                (Some(rt), Some(he)) if he >= 0.0 => (rt * 1000.0 + he) * 1000.0,
                _ => ev.ts,
            });
        } else if ev.name == "ResourceFinish" {
            let finish = num(field(data, "finishTime"));
            row.finish_ts = Some(match finish {
                Some(f) if f > 0.0 => f * 1_000_000.0,
                _ => ev.ts,
            });
            row.encoded_bytes = num(field(data, "encodedDataLength"));
            row.failed = field(data, "didFail") == Some(&Value::Bool(true));
        }
    }
    rows
}

fn key(pid: f64, tid: f64) -> String {
    format!("{}:{}", js_text(pid), js_text(tid))
}

fn build_model(raw: &[Value]) -> Model {
    let mut events: Vec<Ev> = raw.iter().filter_map(normalized).collect();
    events.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    let mut main_threads = HashSet::new();
    let mut main_frame: Option<String> = None;
    let mut main_pid: Option<f64> = None;
    for ev in &events {
        if ev.ph == "M"
            && ev.name == "thread_name"
            && ev.args.get("name") == Some(&json!("CrRendererMain"))
        {
            main_threads.insert(key(ev.pid, ev.tid));
        }
        if ev.name == "TracingStartedInBrowser" && main_frame.is_none() {
            let top = field(ev.data(), "frames")
                .and_then(Value::as_array)
                .and_then(|frames| {
                    frames.iter().find(|f| {
                        f.is_object()
                            && (f.get("isOutermostMainFrame") == Some(&Value::Bool(true))
                                || (f.get("parent").is_none()
                                    && f.get("isOutermostMainFrame").is_none()))
                    })
                });
            main_frame = text(field(top, "frame"), 256);
            main_pid = num(field(top, "processId"));
        }
    }
    let mut navigation = None;
    for ev in &events {
        if ev.name != "navigationStart" {
            continue;
        }
        let url = text(field(ev.data(), "documentLoaderURL"), MAX_URL);
        if !is_main_navigation(ev, &main_frame)
            || !truthy(&url)
            || !url.as_deref().is_some_and(http)
        {
            continue;
        }
        navigation = Some(Navigation {
            ts: ev.ts,
            url: url.unwrap_or_default(),
            navigation_id: text(field(ev.data(), "navigationId"), 256),
        });
        if main_frame.is_none() {
            main_frame = ev.frame();
        }
        main_pid = Some(ev.pid);
        break;
    }
    let targets = target_frames_of(&events, &main_frame);
    if let Some(nav) = &navigation {
        let started = nav.ts;
        let until = events
            .iter()
            .find(|ev| {
                ev.name == "navigationStart" && ev.ts > started && in_main_frame(ev, &main_frame)
            })
            .map_or(f64::INFINITY, |ev| ev.ts);
        let from = started - NAVIGATION_SLACK_US;
        events = events
            .into_iter()
            .filter_map(|mut ev| {
                if ev.ph == "M" {
                    return Some(ev);
                }
                if ev.ts >= from && ev.ts < until {
                    if ev.ts + ev.dur > until {
                        ev.dur = until - ev.ts;
                    }
                    return Some(ev);
                }
                None
            })
            .collect();
    }
    let origin = navigation
        .as_ref()
        .map(|nav| nav.ts)
        .or_else(|| events.iter().find(|ev| ev.ph != "M").map(|ev| ev.ts))
        .unwrap_or(0.0);
    let end = events
        .iter()
        .fold(origin, |latest, ev| latest.max(ev.ts + ev.dur));
    let requests = requests_of(&events, &targets);
    Model {
        events,
        main_threads,
        main_frame,
        main_pid,
        navigation,
        origin,
        end,
        requests,
    }
}

fn for_navigation(model: &Model, ev: &Ev) -> bool {
    let nav_id = text(field(ev.data(), "navigationId"), 256);
    if let Some(wanted) = model
        .navigation
        .as_ref()
        .and_then(|n| n.navigation_id.clone())
        .filter(|s| !s.is_empty())
        && truthy(&nav_id)
    {
        return nav_id.as_deref() == Some(wanted.as_str());
    }
    if let Some(frame) = model.main_frame.as_ref().filter(|f| !f.is_empty()) {
        return ev.frame().as_ref() == Some(frame)
            || field(ev.data(), "isOutermostMainFrame") == Some(&Value::Bool(true));
    }
    true
}

fn fcp_of(model: &Model) -> Option<&Ev> {
    model.events.iter().find(|ev| {
        ev.name == "firstContentfulPaint" && ev.ts >= model.origin && for_navigation(model, ev)
    })
}

struct Lcp {
    ts: f64,
    node_id: Option<f64>,
    kind: Option<String>,
    size: Option<f64>,
    url: Option<String>,
}

fn in_renderer(model: &Model, ev: &Ev) -> bool {
    model.main_pid.is_none_or(|pid| ev.pid == pid)
        && model
            .main_frame
            .as_ref()
            .is_none_or(|frame| ev.frame().as_ref() == Some(frame))
}

fn lcp_of(model: &Model) -> Option<Lcp> {
    let mut found: Option<Lcp> = None;
    let mut index = -1.0;
    let mut image_urls: HashMap<u64, String> = HashMap::new();
    for ev in &model.events {
        if ev.name == "LargestImagePaint::Candidate"
            && ev.ts >= model.origin
            && in_renderer(model, ev)
        {
            let node = num(field(ev.data(), "DOMNodeId"));
            let url = text(field(ev.data(), "imageUrl"), MAX_URL);
            if let (Some(node), Some(url)) = (node, url.filter(|u| !u.is_empty())) {
                image_urls.insert(node.to_bits(), url);
            }
        }
        if ev.ts < model.origin
            || !for_navigation(model, ev)
            || model.main_pid.is_some_and(|pid| ev.pid != pid)
        {
            continue;
        }
        if ev.name == "largestContentfulPaint::Invalidate" {
            found = None;
            index = -1.0;
        }
        if ev.name != "largestContentfulPaint::Candidate" {
            continue;
        }
        let data = ev.data();
        let candidate = num(field(data, "candidateIndex")).unwrap_or(index + 1.0);
        if candidate < index {
            continue;
        }
        index = candidate;
        found = Some(Lcp {
            ts: ev.ts,
            node_id: num(field(data, "nodeId")),
            kind: text(field(data, "type"), 32),
            size: num(field(data, "size")),
            url: text(field(data, "url"), MAX_URL),
        });
    }
    if let Some(lcp) = found.as_mut()
        && !truthy(&lcp.url)
        && let Some(node) = lcp.node_id
    {
        lcp.url = image_urls.get(&node.to_bits()).cloned();
    }
    found
}

fn document_request(model: &Model) -> Option<&Row> {
    let nav = model.navigation.as_ref()?;
    if let Some(loader) = nav.navigation_id.as_ref().filter(|s| !s.is_empty())
        && let Some(row) = model.request(loader)
    {
        return Some(row);
    }
    let want = without_fragment(&nav.url);
    let mut best: Option<&Row> = None;
    for row in &model.requests {
        if without_fragment(&row.url) == want
            && row.send_ts >= model.origin - 1000.0
            && best.is_none_or(|b| row.send_ts < b.send_ts)
        {
            best = Some(row);
        }
    }
    best
}

fn rate(value: f64, (good, poor): (f64, f64)) -> &'static str {
    if value <= good {
        "good"
    } else if value <= poor {
        "needs-improvement"
    } else {
        "poor"
    }
}

fn metric(us: Option<f64>, limits: (f64, f64)) -> Value {
    match us {
        Some(us) if us >= 0.0 => json!({ "ms": n(ms(us)), "rating": rate(ms(us), limits) }),
        _ => Value::Null,
    }
}

fn rel(model: &Model, ts: f64) -> Value {
    n(ms(ts - model.origin))
}

fn request_detail(model: &Model, row: &Row) -> Value {
    json!({
        "requestId": row.request_id,
        "url": row.url,
        "priority": row.priority,
        "renderBlocking": row.render_blocking,
        "mimeType": row.mime_type,
        "status": opt(row.status),
        "startMs": rel(model, row.send_ts),
        "endMs": row.finish_ts.map_or(Value::Null, |f| rel(model, f)),
        "durationMs": row.finish_ts.map_or(Value::Null, |f| n(ms((f - row.send_ts).max(0.0)))),
        "encodedBytes": opt(row.encoded_bytes),
        "failed": row.failed,
    })
}

struct Insight {
    rating: &'static str,
    value: Value,
}

fn insight(
    id: &str,
    title: &str,
    rating: &'static str,
    summary: String,
    savings: Value,
    details: Value,
) -> Insight {
    Insight {
        rating,
        value: json!({ "id": id, "title": title, "rating": rating, "summary": summary, "savingsMs": savings, "details": details }),
    }
}

fn lcp_insight(model: &Model, lcp: Option<&Lcp>, doc: Option<&Row>) -> Option<Insight> {
    let lcp = lcp?;
    let lcp_us = lcp.ts - model.origin;
    let ttfb_end = doc.and_then(|d| d.headers_end_ts);
    let ttfb = ttfb_end.map(|end| (end - model.origin).max(0.0));
    let resource = lcp.url.as_ref().filter(|u| !u.is_empty()).and_then(|u| {
        model
            .requests
            .iter()
            .find(|row| without_fragment(&row.url) == without_fragment(u))
    });
    let mut phases = Map::new();
    phases.insert("ttfbMs".into(), ttfb.map_or(Value::Null, |t| n(ms(t))));
    let mut biggest: (&str, f64) = match ttfb {
        None => ("renderDelayMs", 0.0),
        Some(t) => ("ttfbMs", t),
    };
    let mut note = |key: &'static str, us: f64, phases: &mut Map<String, Value>| {
        let value = us.max(0.0);
        phases.insert(key.into(), n(ms(value)));
        if value > biggest.1 {
            biggest = (key, value);
        }
    };
    match resource.and_then(|r| r.finish_ts.map(|f| (r, f))) {
        Some((row, finish)) => {
            let ready = ttfb_end.unwrap_or(model.origin);
            let load_start = row.send_ts.max(ready).min(lcp.ts);
            let load_end = finish.max(load_start).min(lcp.ts);
            note("loadDelayMs", load_start - ready, &mut phases);
            note("loadDurationMs", load_end - load_start, &mut phases);
            note("renderDelayMs", lcp.ts - load_end, &mut phases);
        }
        None => note(
            "renderDelayMs",
            lcp.ts - ttfb_end.unwrap_or(model.origin),
            &mut phases,
        ),
    }
    let rating = rate(ms(lcp_us), LCP);
    let advice = match biggest.0 {
        "ttfbMs" => {
            "The server answers the document slowly: cache the HTML at the edge, avoid redirects and speed up server work."
        }
        "loadDelayMs" => {
            "The LCP resource is discovered late: reference it in the HTML or preload it with fetchpriority=high."
        }
        "loadDurationMs" => {
            "The LCP resource takes long to download: compress it, serve a smaller size or a modern format, or use a CDN."
        }
        _ => {
            "The LCP element renders late after its content is ready: reduce render-blocking CSS and main-thread work before it paints."
        }
    };
    let phase = biggest.0.strip_suffix("Ms").unwrap_or(biggest.0);
    let summary = format!(
        "LCP at {} ms ({}); the largest phase is {phase}. {advice}",
        js_text(ms(lcp_us)),
        lcp.kind.as_deref().unwrap_or("element")
    );
    let savings = if rating == "good" {
        0.0
    } else {
        ms((lcp_us - LCP.0 * 1000.0).max(0.0))
    };
    Some(insight(
        "lcp-breakdown",
        "Largest Contentful Paint breakdown",
        rating,
        summary.trim().to_owned(),
        n(savings),
        json!({
            "element": { "nodeId": opt(lcp.node_id), "type": lcp.kind, "size": opt(lcp.size), "url": lcp.url },
            "phases": phases,
            "resource": resource.map_or(Value::Null, |r| request_detail(model, r)),
        }),
    ))
}

struct Shift {
    ts: f64,
    score: f64,
    nodes: Vec<f64>,
}

fn shifts_of(model: &Model) -> Vec<Shift> {
    let mut shifts = Vec::new();
    for ev in &model.events {
        if ev.name != "LayoutShift" || ev.ts < model.origin {
            continue;
        }
        if let (Some(main), Some(frame)) = (
            model.main_frame.as_ref().filter(|f| !f.is_empty()),
            ev.frame().filter(|f| !f.is_empty()),
        ) && frame != *main
        {
            continue;
        }
        let data = ev.data();
        if field(data, "had_recent_input") == Some(&Value::Bool(true)) {
            continue;
        }
        let Some(score) = num(field(data, "weighted_score_delta"))
            .or_else(|| num(field(data, "score")))
            .filter(|s| *s > 0.0)
        else {
            continue;
        };
        let nodes = field(data, "impacted_nodes")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| num(field(Some(i), "node_id")))
                    .take(MAX_LISTED)
                    .collect()
            })
            .unwrap_or_default();
        shifts.push(Shift {
            ts: ev.ts,
            score,
            nodes,
        });
    }
    shifts
}

fn worst_window(shifts: &[Shift]) -> (f64, std::ops::Range<usize>) {
    let (mut best_score, mut best_start, mut best_end) = (0.0, 0usize, None::<usize>);
    let (mut start, mut sum) = (0usize, 0.0);
    for (i, shift) in shifts.iter().enumerate() {
        if i > start
            && (shift.ts - shifts[i - 1].ts > SHIFT_GAP_US
                || shift.ts - shifts[start].ts > SHIFT_WINDOW_US)
        {
            start = i;
            sum = 0.0;
        }
        sum += shift.score;
        if sum > best_score {
            best_score = sum;
            best_start = start;
            best_end = Some(i);
        }
    }
    (best_score, best_end.map_or(0..0, |end| best_start..end + 1))
}

fn font_or_image(mime: &Option<String>) -> bool {
    let lower = mime.as_deref().unwrap_or_default().to_ascii_lowercase();
    lower.contains("font") || lower.contains("image")
}

fn cls_insight(
    model: &Model,
    shifts: &[Shift],
    window: &(f64, std::ops::Range<usize>),
) -> Option<Insight> {
    if shifts.is_empty() {
        return None;
    }
    let (score, range) = window;
    let in_window = &shifts[range.clone()];
    let rating = rate(*score, CLS);
    let mut top: Vec<&Shift> = in_window.iter().collect();
    top.sort_by(|a, b| b.score.total_cmp(&a.score));
    top.truncate(MAX_LISTED);
    let culprits: Vec<Value> = top
        .iter()
        .map(|shift| {
            let causes: Vec<Value> = model
                .requests
                .iter()
                .filter(|row| {
                    row.finish_ts
                        .is_some_and(|f| f <= shift.ts && shift.ts - f <= CULPRIT_WINDOW_US)
                        && font_or_image(&row.mime_type)
                })
                .take(3)
                .map(|row| {
                    let font = row
                        .mime_type
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains("font");
                    json!({ "kind": if font { "web-font" } else { "image" }, "url": row.url })
                })
                .collect();
            json!({
                "atMs": rel(model, shift.ts),
                "score": n(round4(shift.score)),
                "nodeIds": shift.nodes.iter().map(|v| n(*v)).collect::<Vec<_>>(),
                "likelyCauses": causes,
            })
        })
        .collect();
    let count = in_window.len();
    Some(insight(
        "cls-culprits",
        "Layout shift culprits",
        rating,
        format!(
            "CLS {} from {count} shift{} in its worst window. Give images and embeds explicit sizes, reserve space for late content, and use font-display with matched fallback metrics.",
            js_text(round4(*score)),
            if count == 1 { "" } else { "s" }
        ),
        Value::Null,
        json!({
            "windowStartMs": in_window.first().map_or(Value::Null, |s| rel(model, s.ts)),
            "culprits": culprits,
        }),
    ))
}

#[derive(Clone)]
struct Interaction {
    kind: Option<String>,
    ts: f64,
    duration: f64,
    input_delay: Option<f64>,
    processing: Option<f64>,
    presentation: Option<f64>,
    node_id: Option<f64>,
}

fn interactions_of(model: &Model) -> Vec<Interaction> {
    let mut order: Vec<u64> = Vec::new();
    let mut by_id: HashMap<u64, Interaction> = HashMap::new();
    for ev in &model.events {
        if ev.name != "EventTiming" || (ev.ph != "b" && ev.ph != "X") || ev.ts < model.origin {
            continue;
        }
        if model.main_pid.is_some_and(|pid| ev.pid != pid) {
            continue;
        }
        let data = ev.data();
        let frame = text(field(data, "frame"), 256).filter(|f| !f.is_empty());
        if let (Some(frame), Some(main)) =
            (&frame, model.main_frame.as_ref().filter(|f| !f.is_empty()))
            && frame != main
        {
            continue;
        }
        let (Some(id), Some(duration)) = (
            num(field(data, "interactionId")),
            num(field(data, "duration")),
        ) else {
            continue;
        };
        if id <= 0.0 || duration < 0.0 {
            continue;
        }
        let stamp = num(field(data, "timeStamp"));
        let start = num(field(data, "processingStart"));
        let end = num(field(data, "processingEnd"));
        let parts = match (stamp, start, end) {
            (Some(s), Some(p), Some(e)) if p >= s && e >= p => Some((s, p, e)),
            _ => None,
        };
        let entry = Interaction {
            kind: text(field(data, "type"), 64),
            ts: ev.ts,
            duration,
            input_delay: parts.map(|(s, p, _)| js_round((p - s) * 10.0) / 10.0),
            processing: parts.map(|(_, p, e)| js_round((e - p) * 10.0) / 10.0),
            presentation: parts
                .map(|(s, _, e)| (js_round((s + duration - e) * 10.0) / 10.0).max(0.0)),
            node_id: num(field(data, "nodeId")),
        };
        let slot = id.to_bits();
        match by_id.get(&slot) {
            None => {
                order.push(slot);
                by_id.insert(slot, entry);
            }
            Some(known) if entry.duration > known.duration => {
                by_id.insert(slot, entry);
            }
            Some(_) => {}
        }
    }
    order
        .into_iter()
        .filter_map(|slot| by_id.remove(&slot))
        .collect()
}

fn inp_of(interactions: &[Interaction]) -> Option<Interaction> {
    if interactions.is_empty() {
        return None;
    }
    let mut sorted = interactions.to_vec();
    sorted.sort_by(|a, b| b.duration.total_cmp(&a.duration));
    let at = (sorted.len() - 1).min(sorted.len() / 50);
    Some(sorted[at].clone())
}

fn inp_insight(model: &Model, inp: Option<&Interaction>, count: usize) -> Option<Insight> {
    let inp = inp?;
    let rating = rate(inp.duration, INP);
    let phases = [
        ("inputDelayMs", inp.input_delay),
        ("processingMs", inp.processing),
        ("presentationMs", inp.presentation),
    ];
    let mut present: Vec<(&str, f64)> = phases
        .iter()
        .filter_map(|(k, v)| v.map(|v| (*k, v)))
        .collect();
    present.sort_by(|a, b| b.1.total_cmp(&a.1));
    let advice = match present.first().map(|p| p.0) {
        Some("inputDelayMs") => {
            "Other main-thread work delayed the handler: break up long tasks running when people interact."
        }
        Some("processingMs") => {
            "The event handlers themselves are slow: do less work in them or yield before non-urgent work."
        }
        Some(_) => {
            "Rendering the next frame is slow: reduce DOM size, layout and style work caused by the update."
        }
        None => "",
    };
    let summary = format!(
        "INP {} ms ({}, {count} interaction{}). {advice}",
        js_text(inp.duration),
        inp.kind.as_deref().unwrap_or("interaction"),
        if count == 1 { "" } else { "s" }
    );
    let savings = if rating == "good" {
        0.0
    } else {
        (inp.duration - INP.0).max(0.0)
    };
    Some(insight(
        "inp-breakdown",
        "Interaction to Next Paint breakdown",
        rating,
        summary.trim().to_owned(),
        n(savings),
        json!({
            "interaction": { "type": inp.kind, "atMs": rel(model, inp.ts), "nodeId": opt(inp.node_id), "durationMs": n(inp.duration) },
            "phases": { "inputDelayMs": opt(inp.input_delay), "processingMs": opt(inp.processing), "presentationMs": opt(inp.presentation) },
        }),
    ))
}

const ATTRIBUTABLE: &[&str] = &[
    "EvaluateScript",
    "v8.compile",
    "v8.evaluateModule",
    "FunctionCall",
    "TimerFire",
    "EventDispatch",
    "FireAnimationFrame",
    "ParseHTML",
    "Layout",
    "UpdateLayoutTree",
    "Paint",
    "XHRReadyStateChange",
    "RunMicrotasks",
];

fn long_tasks_of(model: &Model) -> Vec<&Ev> {
    model
        .events
        .iter()
        .filter(|ev| {
            ev.ph == "X"
                && ev.ts >= model.origin
                && (ev.name == "RunTask" || ev.name == "ThreadControllerImpl::RunTask")
                && ev.dur > LONG_TASK_US
                && (model.main_threads.is_empty()
                    || model.main_threads.contains(&key(ev.pid, ev.tid)))
                && model.main_pid.is_none_or(|pid| ev.pid == pid)
        })
        .collect()
}

fn attribution(model: &Model, task: &Ev) -> Value {
    let mut best: Option<&Ev> = None;
    for ev in &model.events {
        if ev.ts > task.ts + task.dur {
            break;
        }
        if ev.ts < task.ts
            || ev.pid != task.pid
            || ev.tid != task.tid
            || !ATTRIBUTABLE.contains(&ev.name.as_str())
        {
            continue;
        }
        if best.is_none_or(|b| ev.dur > b.dur) {
            best = Some(ev);
        }
    }
    let Some(best) = best else {
        return Value::Null;
    };
    json!({
        "activity": best.name,
        "url": text(field(best.data(), "url"), MAX_URL),
        "functionName": text(field(best.data(), "functionName"), 256),
        "durationMs": n(ms(best.dur)),
    })
}

fn long_task_insight(
    model: &Model,
    tasks: &[&Ev],
    fcp: Option<&Ev>,
) -> (Option<Insight>, Option<f64>) {
    let from = fcp.map_or(model.origin, |f| f.ts);
    let tbt: f64 = tasks
        .iter()
        .map(|task| {
            let clipped = (task.ts + task.dur).min(model.end) - task.ts.max(from);
            (clipped - LONG_TASK_US).max(0.0)
        })
        .sum();
    if tasks.is_empty() {
        return (None, (!model.events.is_empty()).then_some(0.0));
    }
    let mut top: Vec<&&Ev> = tasks.iter().collect();
    top.sort_by(|a, b| b.dur.total_cmp(&a.dur));
    top.truncate(MAX_LISTED);
    let rating = rate(ms(tbt), TBT);
    let count = tasks.len();
    (
        Some(insight(
            "long-tasks",
            "Long main-thread tasks",
            rating,
            format!(
                "{count} task{} over 50 ms; {} ms total blocking time after first paint. Split work into smaller chunks, defer non-critical scripts and move heavy work off the main thread.",
                if count == 1 { "" } else { "s" },
                js_text(ms(tbt))
            ),
            n(ms(tbt)),
            json!({ "tasks": top.iter().map(|task| json!({ "startMs": rel(model, task.ts), "durationMs": n(ms(task.dur)), "attribution": attribution(model, task) })).collect::<Vec<_>>() }),
        )),
        Some(tbt),
    )
}

fn blocked_span(rows: &[&Row], from: f64, limit: f64) -> f64 {
    let mut spans: Vec<(f64, f64)> = rows
        .iter()
        .map(|row| {
            (
                row.send_ts.max(from),
                row.finish_ts.unwrap_or(limit).min(limit),
            )
        })
        .filter(|(start, end)| end > start)
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0.0;
    let mut reach = f64::NEG_INFINITY;
    for (start, end) in spans {
        if end <= reach {
            continue;
        }
        total += end - start.max(reach);
        reach = end;
    }
    total
}

fn render_blocking_insight(model: &Model, fcp: Option<&Ev>, doc: Option<&Row>) -> Option<Insight> {
    let limit = fcp.map_or(model.end, |f| f.ts);
    let mut rows: Vec<&Row> = model
        .requests
        .iter()
        .filter(|row| {
            row.render_blocking
                .as_deref()
                .is_some_and(|b| b == "blocking" || b == "in_body_parser_blocking")
                && row.send_ts <= limit
                && doc.is_none_or(|d| d.request_id != row.request_id)
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let savings = blocked_span(
        &rows,
        doc.and_then(|d| d.headers_end_ts).unwrap_or(model.origin),
        limit,
    );
    let rating = if ms(savings) >= 300.0 {
        "poor"
    } else if ms(savings) >= 100.0 {
        "needs-improvement"
    } else {
        "good"
    };
    let count = rows.len();
    let span = |row: &Row| row.finish_ts.unwrap_or(limit) - row.send_ts;
    rows.sort_by(|a, b| span(b).total_cmp(&span(a)));
    Some(insight(
        "render-blocking",
        "Render-blocking requests",
        rating,
        format!(
            "{count} request{} the first paint for {} ms. Inline critical CSS, defer or async scripts, and load the rest later.",
            if count == 1 { " blocks" } else { "s block" },
            js_text(ms(savings))
        ),
        n(ms(savings)),
        json!({ "requests": rows.iter().take(MAX_LISTED).map(|row| request_detail(model, row)).collect::<Vec<_>>() }),
    ))
}

fn document_insight(model: &Model, doc: Option<&Row>) -> Option<Insight> {
    let doc = doc?;
    let end = doc.headers_end_ts?;
    let ttfb = (end - model.origin).max(0.0);
    let rating = rate(ms(ttfb), TTFB);
    let redirected = doc.status.is_some_and(|s| (300.0..400.0).contains(&s));
    let summary = format!(
        "The server sent the document's first byte after {} ms{}. {}",
        js_text(ms(ttfb)),
        if redirected {
            " and answered with a redirect"
        } else {
            ""
        },
        if rating == "good" {
            ""
        } else {
            "Cache the HTML at the edge, avoid redirects, and speed up server work."
        }
    );
    let savings = if rating == "good" {
        0.0
    } else {
        ms((ttfb - TTFB.0 * 1000.0).max(0.0))
    };
    Some(insight(
        "document-latency",
        "Document request latency",
        rating,
        summary.trim().to_owned(),
        n(savings),
        json!({ "request": request_detail(model, doc), "ttfbMs": n(ms(ttfb)), "redirected": redirected }),
    ))
}

fn network_insight(model: &Model, lcp: Option<&Lcp>) -> Option<Insight> {
    let limit = lcp.map_or(model.end, |l| l.ts);
    let rows: Vec<&Row> = model
        .requests
        .iter()
        .filter(|row| row.send_ts <= limit && row.finish_ts.is_some())
        .collect();
    if rows.is_empty() {
        return None;
    }
    let took = |row: &Row| row.finish_ts.unwrap_or(row.send_ts) - row.send_ts;
    let slow = rows.iter().filter(|row| took(row) >= 1_000_000.0).count();
    let large = rows
        .iter()
        .filter(|row| row.encoded_bytes.unwrap_or(0.0) >= 500_000.0)
        .count();
    let failed = rows
        .iter()
        .filter(|row| row.failed || row.status.unwrap_or(0.0) >= 400.0)
        .count();
    let mut top = rows.clone();
    top.sort_by(|a, b| took(b).total_cmp(&took(a)));
    top.truncate(MAX_LISTED);
    let rating = if slow + large + failed == 0 {
        "good"
    } else if slow > 2 || large > 2 || failed > 0 {
        "poor"
    } else {
        "needs-improvement"
    };
    let count = rows.len();
    Some(insight(
        "network-bottlenecks",
        "Network bottlenecks before LCP",
        rating,
        format!(
            "{count} request{} before LCP: {slow} took over a second, {large} were over 500 KB, {failed} failed.",
            if count == 1 { "" } else { "s" }
        ),
        Value::Null,
        json!({
            "slowest": top.iter().map(|row| request_detail(model, row)).collect::<Vec<_>>(),
            "slowCount": slow,
            "largeCount": large,
            "failedCount": failed,
        }),
    ))
}

fn rank(rating: &str) -> u8 {
    match rating {
        "poor" => 0,
        "needs-improvement" => 1,
        _ => 2,
    }
}

pub fn analyze_trace(input: &Value) -> Value {
    let (raw, truncated) = trace_events_of(input);
    let model = build_model(&raw);
    let fcp = fcp_of(&model);
    let lcp = lcp_of(&model);
    let doc = document_request(&model);
    let shifts = shifts_of(&model);
    let window = worst_window(&shifts);
    let interactions = interactions_of(&model);
    let inp = inp_of(&interactions);
    let tasks = long_tasks_of(&model);
    let (long_tasks, tbt) = long_task_insight(&model, &tasks, fcp);
    let mut insights: Vec<Insight> = [
        lcp_insight(&model, lcp.as_ref(), doc),
        cls_insight(&model, &shifts, &window),
        inp_insight(&model, inp.as_ref(), interactions.len()),
        long_tasks,
        render_blocking_insight(&model, fcp, doc),
        document_insight(&model, doc),
        network_insight(&model, lcp.as_ref()),
    ]
    .into_iter()
    .flatten()
    .collect();
    insights.sort_by_key(|i| rank(i.rating));
    json!({
        "navigation": model.navigation.as_ref().map(|nav| json!({ "url": nav.url, "navigationId": nav.navigation_id })),
        "metrics": {
            "fcp": fcp.map_or(Value::Null, |f| metric(Some(f.ts - model.origin), FCP)),
            "lcp": lcp.as_ref().map_or(Value::Null, |l| metric(Some(l.ts - model.origin), LCP)),
            "ttfb": doc.and_then(|d| d.headers_end_ts).map_or(Value::Null, |e| metric(Some(e - model.origin), TTFB)),
            "tbt": metric(tbt, TBT),
            "inp": inp.as_ref().map_or(Value::Null, |i| json!({ "ms": n(i.duration), "rating": rate(i.duration, INP) })),
            "cls": { "value": n(round4(window.0)), "rating": rate(window.0, CLS) },
        },
        "insights": insights.into_iter().map(|i| i.value).collect::<Vec<_>>(),
        "counts": {
            "events": model.events.len(),
            "requests": model.requests.len(),
            "layoutShifts": shifts.len(),
            "interactions": interactions.len(),
            "longTasks": tasks.len(),
        },
        "truncated": truncated,
    })
}

pub fn overall_rating(result: &Value) -> &'static str {
    let metrics = &result["metrics"];
    let mut ratings: Vec<&str> = result["insights"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i["rating"].as_str())
        .collect();
    for key in ["fcp", "lcp", "ttfb", "tbt", "inp"] {
        if let Some(r) = metrics[key]["rating"].as_str() {
            ratings.push(r);
        }
    }
    if result["counts"]["layoutShifts"].as_u64().unwrap_or(0) > 0
        && let Some(r) = metrics["cls"]["rating"].as_str()
    {
        ratings.push(r);
    }
    if ratings.contains(&"poor") {
        "poor"
    } else if ratings.contains(&"needs-improvement") {
        "needs-improvement"
    } else {
        "good"
    }
}
