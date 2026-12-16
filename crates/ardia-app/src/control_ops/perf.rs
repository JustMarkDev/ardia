use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::devtools::TRANSPORT_LOSS;
use super::devtools_inspect::{Inspection, SESSION_ENDED};
use super::kit::{bad, failed, or_done, refused};
use super::table::{Done, SocketMethod, method};
use super::targets::{Serving, tab_of, timer};
use super::trace::{MAX_TRACE_EVENTS, analyze_trace, overall_rating, trace_events_of};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const INSIGHT_IDS: [&str; 7] = [
    "lcp-breakdown",
    "cls-culprits",
    "inp-breakdown",
    "long-tasks",
    "render-blocking",
    "document-latency",
    "network-bottlenecks",
];
pub const TRACE_CATEGORIES: [&str; 12] = [
    "blink.user_timing",
    "devtools.timeline",
    "disabled-by-default-devtools.timeline",
    "disabled-by-default-devtools.timeline.frame",
    "disabled-by-default-devtools.timeline.stack",
    "latencyInfo",
    "loading",
    "navigation",
    "rail",
    "toplevel",
    "v8.execute",
    "disabled-by-default-v8.compile",
];
const COMPLETE_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(50);
pub const FIELD_DATA_ENDPOINT: &str =
    "https://chromeuxreport.googleapis.com/v1/records:queryRecord";
const FIELD_DATA_TIMEOUT: Duration = Duration::from_secs(8);
const FIELD_METRICS: [&str; 5] = [
    "largest_contentful_paint",
    "cumulative_layout_shift",
    "interaction_to_next_paint",
    "first_contentful_paint",
    "experimental_time_to_first_byte",
];

fn count(field: &'static str, by: u64) {
    if by > 0 {
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(consent.as_ref(), field, by);
    }
}

fn timed(input: &Value) -> Value {
    let started = Instant::now();
    let result = analyze_trace(input);
    count(
        "cli_devtools_trace_analysis_ms",
        started.elapsed().as_millis() as u64,
    );
    result
}

fn only(mut result: Value, insight: Option<&Value>) -> Value {
    if let Some(wanted) = insight.and_then(Value::as_str)
        && let Some(list) = result["insights"].as_array_mut()
    {
        list.retain(|i| i["id"] == wanted);
    }
    result
}

fn finish(result: Value, truncated: bool, insight: Option<&Value>) -> Map<String, Value> {
    let rating = overall_rating(&result);
    let mut out = result;
    let was = out["truncated"].as_bool().unwrap_or(false);
    out["truncated"] = json!(was || truncated);
    let mut fields = match only(out, insight) {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    fields.insert("rating".into(), json!(rating));
    fields
}

fn perf_insight(_: &AppCoordinator, _: u64, params: &Value) -> Result<Value, ControlError> {
    let (events, truncated) = trace_events_of(params.get("trace").unwrap_or(&Value::Null));
    if events.is_empty() {
        return Err(bad(
            "trace must be a list of trace events or an object with traceEvents.",
        ));
    }
    let result = timed(&Value::Array(events));
    Ok(Value::Object(finish(
        result,
        truncated,
        params.get("insight"),
    )))
}

pub fn field_data_origin(page: &str) -> Result<String, ControlError> {
    let not_web = || bad("Field data needs the tab to show a web page.");
    let url = url::Url::parse(page).map_err(|_| not_web())?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(not_web());
    }
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return Err(refused(
            "Field data isn't asked for addresses with a user name or password in them.",
        ));
    }
    Ok(url.origin().ascii_serialization())
}

fn js_number(value: Option<&Value>) -> Option<f64> {
    let n = match value? {
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                Some(0.0)
            } else {
                t.parse::<f64>().ok()
            }
        }
        other => other.as_f64(),
    }?;
    n.is_finite().then_some(n)
}

fn metric_of(raw: &Value) -> Value {
    let histogram = raw.get("histogram").and_then(Value::as_array);
    let density = |i: usize| {
        histogram
            .and_then(|h| h.get(i))
            .filter(|b| b.is_object())
            .and_then(|b| js_number(b.get("density")))
    };
    let p75 = raw
        .get("percentiles")
        .filter(|p| p.is_object())
        .and_then(|p| js_number(p.get("p75")));
    json!({
        "p75": p75.map(super::trace::n),
        "good": density(0).map(super::trace::n),
        "poor": density(2).map(super::trace::n),
    })
}

fn api_key_ok(key: &str) -> bool {
    (10..=200).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

async fn fetch_field_data(
    page: &str,
    key: &str,
    form_factor: Option<String>,
) -> Result<Value, ControlError> {
    let origin = field_data_origin(page)?;
    if !api_key_ok(key) {
        return Err(bad(
            "fieldDataKey must be an API key made of letters, digits, - and _.",
        ));
    }
    let couldnt = || failed("Field data couldn't be fetched.");
    let transport = crate::net::shared().ok_or_else(couldnt)?;
    let mut body = json!({ "origin": origin, "metrics": FIELD_METRICS });
    if let Some(form) = &form_factor {
        body["formFactor"] = json!(form);
    }
    let url = format!("{FIELD_DATA_ENDPOINT}?key={key}");
    let (sent, reply) = futures::channel::oneshot::channel();
    let started = crate::counted::thread_under("field data", crate::counted::token(), move || {
        let answer = transport.send(
            "POST",
            &url,
            &[("Content-Type", "application/json".to_owned())],
            Some(body.to_string().into_bytes()),
        );
        let _ = sent.send(answer);
    });
    if started.is_err() {
        return Err(couldnt());
    }
    let answer = futures::future::select(reply, Box::pin(timer(FIELD_DATA_TIMEOUT))).await;
    let reply = match answer {
        futures::future::Either::Left((Ok(Ok(reply)), _)) => reply,
        _ => return Err(couldnt()),
    };
    if reply.status == 404 {
        return Ok(json!({ "origin": origin, "found": false }));
    }
    if !reply.ok() {
        return Err(failed(format!(
            "Field data answered HTTP {}.",
            reply.status
        )));
    }
    let parsed = reply.json().ok_or_else(couldnt)?;
    let record = parsed
        .get("record")
        .filter(|r| r.is_object())
        .cloned()
        .unwrap_or(json!({}));
    let raw = record
        .get("metrics")
        .filter(|m| m.is_object())
        .cloned()
        .unwrap_or(json!({}));
    let mut metrics = Map::new();
    for name in FIELD_METRICS {
        if let Some(found) = raw.get(name) {
            metrics.insert(name.into(), metric_of(found));
        }
    }
    Ok(json!({
        "origin": origin,
        "formFactor": form_factor,
        "metrics": metrics,
        "collectionPeriod": record.get("collectionPeriod").filter(|c| c.is_object()).cloned().unwrap_or(Value::Null),
    }))
}

struct Recording {
    events: Vec<Value>,
    truncated: bool,
    complete: bool,
}

fn absorb(
    events: &mut Vec<Value>,
    truncated: &mut bool,
    batch: Vec<(String, Value)>,
) -> Option<Value> {
    let mut done = None;
    for (method, params) in batch {
        if method == TRANSPORT_LOSS {
            *truncated = true;
            continue;
        }
        if method == "Tracing.tracingComplete" && done.is_none() {
            done = Some(params);
            continue;
        }
        let Some(chunk) = (method == "Tracing.dataCollected")
            .then(|| params.get("value").and_then(Value::as_array).cloned())
            .flatten()
        else {
            continue;
        };
        let room = MAX_TRACE_EVENTS.saturating_sub(events.len());
        if room == 0 {
            *truncated = true;
            continue;
        }
        if chunk.len() > room {
            *truncated = true;
        }
        events.extend(chunk.into_iter().take(room));
    }
    done
}

async fn record(
    inspection: &Inspection,
    duration: Duration,
    reload: bool,
    serving: &Serving,
) -> Result<Recording, ControlError> {
    let mut events = Vec::new();
    let mut truncated = false;
    inspection
        .send(
            "Tracing.start",
            json!({ "transferMode": "ReportEvents", "traceConfig": { "recordMode": "recordUntilFull", "includedCategories": TRACE_CATEGORIES, "excludedCategories": ["*"] } }),
        )
        .await?;
    if reload {
        serving.still()?;
        inspection
            .send("Page.reload", json!({ "ignoreCache": false }))
            .await?;
    }
    let _ = timer(duration).await;
    if inspection.is_closed() {
        return Err(failed(SESSION_ENDED));
    }
    absorb(&mut events, &mut truncated, inspection.events()?);
    inspection.send("Tracing.end", json!({})).await?;
    let started = Instant::now();
    let mut finished = None;
    while finished.is_none() && started.elapsed() < COMPLETE_TIMEOUT {
        let Ok(batch) = inspection.events() else {
            break;
        };
        finished = absorb(&mut events, &mut truncated, batch);
        if finished.is_none() {
            let _ = timer(POLL).await;
        }
    }
    let complete = finished.is_some();
    if finished.as_ref().and_then(|f| f.get("dataLossOccurred")) == Some(&Value::Bool(true)) {
        truncated = true;
    }
    if !complete && events.is_empty() {
        return Err(failed(
            "The trace didn't finish in time, so there's nothing to analyse.",
        ));
    }
    Ok(Recording {
        events,
        truncated,
        complete,
    })
}

fn perf_trace(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    let reload = params.get("reload") == Some(&Value::Bool(true));
    let duration_ms = params
        .get("durationMs")
        .and_then(Value::as_u64)
        .unwrap_or(5000);
    let ask = if params.get("includeFieldData") == Some(&Value::Bool(true)) {
        match params.get("fieldDataKey").and_then(Value::as_str) {
            Some(key) => Some((
                key.to_owned(),
                params
                    .get("formFactor")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            )),
            None => {
                return done(Err(bad("includeFieldData needs fieldDataKey.")));
            }
        }
    } else {
        None
    };
    let target = super::tab_engine::engine_tab(c, &tab);
    let owns = match (reload, c.engine(), &target) {
        (true, Some(engine), Some(target)) => Some(engine.call_service(
            "ac_cli_owns_tab",
            &target.profile,
            &json!({ "tab": target.chrome_tab }).to_string(),
        )),
        _ => None,
    };
    let serving = Serving::new(c, connection, "devtools.perfTrace");
    let weak = c.weak();
    c.spawn(async move {
        let outcome = async {
            if reload {
                let owned = match owns {
                    Some(reply) => reply.await.ok().and_then(|r| r.get("owned").and_then(Value::as_bool)).unwrap_or(false),
                    None => false,
                };
                if !owned {
                    return Err(refused("Only a tab the ardia command opened can be reloaded for a trace."));
                }
            }
            let coordinator = serving.still()?;
            let inspection = Inspection::open(&coordinator, &tab).await?;
            drop(coordinator);
            let recorded = match serving.still() {
                Ok(_) => record(&inspection, Duration::from_millis(duration_ms), reload, &serving).await,
                Err(problem) => Err(problem),
            };
            inspection.close();
            let recording = recorded?;
            serving.still()?;
            let result = timed(&Value::Array(recording.events));
            count("cli_devtools_traces", 1);
            let traced = result["navigation"]["url"]
                .as_str()
                .filter(|u| field_data_origin(u).is_ok())
                .map(str::to_owned);
            let field_data = match ask {
                None => Value::Null,
                Some((key, form)) => {
                    let page = weak
                        .upgrade()
                        .and_then(|c| c.store().snapshot().tab(tab.as_str()).map(|t| t.url.clone()))
                        .unwrap_or_default();
                    match (field_data_origin(&page), traced) {
                        (Err(_), _) => json!({ "skipped": "The tab no longer shows a web page." }),
                        (Ok(_), None) => json!({ "skipped": "The trace has no page load to tie field data to; record with reload." }),
                        (Ok(origin), Some(traced)) if field_data_origin(&traced).ok().as_deref() != Some(origin.as_str()) => {
                            json!({ "skipped": "The page changed origin during the trace, so field data wouldn't match it." })
                        }
                        (Ok(_), Some(_)) => {
                            count("cli_devtools_field_data_requests", 1);
                            fetch_field_data(&page, &key, form).await?
                        }
                    }
                }
            };
            let mut fields = Map::new();
            fields.insert("tab".into(), json!(tab.as_str()));
            fields.insert("durationMs".into(), json!(duration_ms));
            fields.insert("reloaded".into(), json!(reload));
            fields.insert("complete".into(), json!(recording.complete));
            fields.extend(finish(result, recording.truncated, params.get("insight")));
            fields.insert("fieldData".into(), field_data);
            Ok(Value::Object(fields))
        }
        .await;
        if outcome.is_err() {
            count("cli_devtools_trace_failures", 1);
        }
        done(outcome)
    });
}

fn insight_param() -> Value {
    json!({ "type": "string", "enum": INSIGHT_IDS, "description": "Answer only this insight" })
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "devtools.perfTrace", false, Later(perf_trace) wait Some(Duration::from_secs(100)), "{tab, durationMs, reloaded, complete, navigation, metrics:{fcp, lcp, ttfb, tbt, inp, cls}, insights:[{id, title, rating, summary, savingsMs, details}], counts, truncated, rating, fieldData}",
        "Record a performance trace of a tab in its own DevTools session (no emulation or network override of yours is touched) and answer Core Web Vitals with insights: LCP phases, layout-shift culprits, INP phases, long tasks, render-blocking and slow requests. reload needs a tab the command opened",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "durationMs": { "type": "integer", "description": "How long to record, in milliseconds (default 5000)", "minimum": 250, "maximum": 30000 },
            "reload": { "type": "boolean", "description": "Reload the tab at the start so loading metrics are measured; only for a tab the command opened" },
            "insight": insight_param(),
            "includeFieldData": { "type": "boolean", "description": "Also ask the public field-data service for real-user metrics of the traced page's origin. Off unless you set it; sends only that origin, never a path or query" },
            "fieldDataKey": { "type": "string", "description": "Your API key for the field-data service; needed with includeFieldData" },
            "formFactor": { "type": "string", "enum": ["PHONE", "DESKTOP", "TABLET"], "description": "Field data for one device class; all when left out" }
        }, "required": ["tab"], "additionalProperties": false })
    },
    method! {
        "devtools.perfInsight", false, Now(perf_insight), "{navigation, metrics, insights, counts, truncated, rating}",
        "Analyse a trace you already have (a list of trace events, or {traceEvents}) into the same metrics and insights devtools.perfTrace answers",
        json!({ "type": "object", "properties": {
            "trace": { "type": ["array", "object"], "description": "Trace events, or an object with traceEvents" },
            "insight": insight_param()
        }, "required": ["trace"], "additionalProperties": false })
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traces_are_analysed_like_the_old_app() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("fixtures/traces.json")).expect("fixture parses");
        assert!(cases.len() >= 4);
        for case in cases {
            let got = perf_insight_value(&case["params"]);
            let want = match case.get("error") {
                Some(e) => Err(e.as_str().unwrap_or_default().to_owned()),
                None => Ok(case["result"].clone()),
            };
            assert_eq!(got, want, "{}", case["name"]);
        }
    }

    fn perf_insight_value(params: &Value) -> Result<Value, String> {
        let (events, truncated) = trace_events_of(params.get("trace").unwrap_or(&Value::Null));
        if events.is_empty() {
            return Err(
                "trace must be a list of trace events or an object with traceEvents.".into(),
            );
        }
        Ok(Value::Object(finish(
            analyze_trace(&Value::Array(events)),
            truncated,
            params.get("insight"),
        )))
    }

    #[test]
    fn field_data_sends_only_a_web_origin() {
        assert_eq!(
            field_data_origin("https://a.test/p?q#f").ok().as_deref(),
            Some("https://a.test")
        );
        assert_eq!(
            field_data_origin("file:///x").err().map(|e| e.code),
            Some("bad_request")
        );
        assert_eq!(
            field_data_origin("https://u:p@a.test/")
                .err()
                .map(|e| e.code),
            Some("refused")
        );
        assert!(api_key_ok("AIzaSy-abc_123"));
        assert!(!api_key_ok("short"));
        assert!(!api_key_ok("has space in it ok"));
    }
}
