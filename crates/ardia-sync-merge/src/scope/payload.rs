use serde_json::Value;

use super::{LogFile, Op, Origin, SnapshotFile, SyncFile, SyncRecord, count_of};
use crate::Millis;
use crate::canon::js_json;

fn is_count(v: &Value) -> bool {
    v.as_u64().is_some() || count_of(v).is_some()
}

fn is_time(v: &Value) -> bool {
    v.as_f64().is_some_and(f64::is_finite)
}

fn has_value(o: &serde_json::Map<String, Value>) -> bool {
    o.contains_key("v")
}

fn is_op(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        o.get("k").is_some_and(Value::is_string)
            && o.get("h").is_some_and(Value::is_string)
            && has_value(o)
    })
}

fn is_origin(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| a.len() == 2 && a[0].is_string() && is_count(&a[1]))
}

fn is_record(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        o.get("h").is_some_and(Value::is_string)
            && o.get("o").is_some_and(is_origin)
            && has_value(o)
    })
}

fn map_of(v: Option<&Value>, item: fn(&Value) -> bool) -> bool {
    v.and_then(Value::as_object)
        .is_some_and(|o| o.values().all(item))
}

fn origin_of(v: &Value) -> Origin {
    let list = v.as_array();
    let device = list
        .and_then(|l| l.first())
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let seq = list.and_then(|l| l.get(1)).and_then(count_of).unwrap_or(0);
    (device, seq)
}

fn millis_of(v: &Value) -> Millis {
    crate::json::as_millis(v).unwrap_or(0)
}

pub fn parse_sync_file(payload: &str) -> Option<SyncFile> {
    let file: Value = serde_json::from_str(payload).ok()?;
    let o = file.as_object()?;
    if o.get("v").and_then(Value::as_f64) != Some(1.0)
        || !o.get("device").is_some_and(Value::is_string)
        || !o.get("at").is_some_and(is_time)
    {
        return None;
    }
    let device = o["device"].as_str()?.to_owned();
    let at = millis_of(&o["at"]);
    match o.get("kind").and_then(Value::as_str) {
        Some("log") => {
            let seq = o.get("seq").filter(|v| is_count(v)).and_then(count_of)?;
            let ops = o.get("ops")?.as_array()?;
            if !ops.iter().all(is_op) {
                return None;
            }
            let ops = ops
                .iter()
                .map(|op| Op {
                    k: op["k"].as_str().unwrap_or_default().to_owned(),
                    h: op["h"].as_str().unwrap_or_default().to_owned(),
                    v: op["v"].clone(),
                })
                .collect();
            Some(SyncFile::Log(LogFile {
                v: 1,
                kind: "log".into(),
                device,
                seq,
                at,
                ops,
            }))
        }
        Some("snapshot") => {
            if !map_of(o.get("vv"), is_count)
                || !map_of(o.get("seen"), is_time)
                || !map_of(o.get("records"), is_record)
            {
                return None;
            }
            let vv = o["vv"]
                .as_object()?
                .iter()
                .map(|(k, v)| (k.clone(), count_of(v).unwrap_or(0)))
                .collect();
            let seen = o["seen"]
                .as_object()?
                .iter()
                .map(|(k, v)| (k.clone(), millis_of(v)))
                .collect();
            let records = o["records"]
                .as_object()?
                .iter()
                .map(|(k, r)| {
                    (
                        k.clone(),
                        SyncRecord {
                            h: r["h"].as_str().unwrap_or_default().to_owned(),
                            v: r["v"].clone(),
                            o: origin_of(&r["o"]),
                        },
                    )
                })
                .collect();
            Some(SyncFile::Snapshot(SnapshotFile {
                v: 1,
                kind: "snapshot".into(),
                device,
                at,
                vv,
                seen,
                records,
            }))
        }
        _ => None,
    }
}

pub fn log_payload(file: &LogFile) -> String {
    let mut out = format!(
        "{{\"v\":1,\"kind\":\"log\",\"device\":{},\"seq\":{},\"at\":{},\"ops\":[",
        js_json(&Value::from(file.device.clone())),
        file.seq,
        file.at
    );
    for (i, op) in file.ops.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"k\":{},\"h\":{},\"v\":{}}}",
            js_json(&Value::from(op.k.clone())),
            js_json(&Value::from(op.h.clone())),
            js_json(&op.v)
        ));
    }
    out.push_str("]}");
    out
}

pub fn snapshot_payload(file: &SnapshotFile) -> String {
    let mut out = format!(
        "{{\"v\":1,\"kind\":\"snapshot\",\"device\":{},\"at\":{},\"vv\":{},\"seen\":{},\"records\":{{",
        js_json(&Value::from(file.device.clone())),
        file.at,
        serde_json::to_string(&file.vv).unwrap_or_else(|_| "{}".into()),
        serde_json::to_string(&file.seen).unwrap_or_else(|_| "{}".into())
    );
    for (i, (key, record)) in file.records.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{}:{{\"h\":{},\"v\":{},\"o\":[{},{}]}}",
            js_json(&Value::from(key.clone())),
            js_json(&Value::from(record.h.clone())),
            js_json(&record.v),
            js_json(&Value::from(record.o.0.clone())),
            record.o.1
        ));
    }
    out.push_str("}}");
    out
}
