use serde_json::{Value, json};
use std::io::Write;
use std::sync::{Arc, Mutex};

pub const PARSE_ERROR: i64 = -32700;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const ENGINE_ERROR: i64 = 1000;
pub const PASSWORD_REQUIRED: i64 = 1001;
pub const INVALID_PASSWORD: i64 = 1002;
pub const UNKNOWN_DOCUMENT: i64 = 1003;
pub const PAGE_OUT_OF_RANGE: i64 = 1004;
pub const CANCELLED: i64 = 1005;
pub const IO_ERROR: i64 = 1006;
pub const UNSUPPORTED: i64 = 1007;

#[derive(Debug, Clone)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }

    pub fn io(e: std::io::Error) -> Self {
        Self::new(IO_ERROR, e.to_string())
    }
}

impl From<reader_core::Error> for RpcError {
    fn from(e: reader_core::Error) -> Self {
        use reader_core::ErrorKind;
        let code = match e.kind {
            ErrorKind::PageOutOfRange => PAGE_OUT_OF_RANGE,
            ErrorKind::Cancelled => CANCELLED,
            ErrorKind::Io => IO_ERROR,
            ErrorKind::InvalidArgument => INVALID_PARAMS,
            ErrorKind::Unsupported => UNSUPPORTED,
            _ => ENGINE_ERROR,
        };
        Self::new(code, e.to_string())
    }
}

impl From<std::io::Error> for RpcError {
    fn from(e: std::io::Error) -> Self {
        Self::io(e)
    }
}

pub type RpcResult = Result<Value, RpcError>;

#[derive(Clone)]
pub struct Out {
    inner: Arc<Mutex<std::io::Stdout>>,
}

impl Out {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(std::io::stdout())),
        }
    }

    fn line(&self, value: &Value) {
        let Ok(mut text) = serde_json::to_vec(value) else {
            return;
        };
        text.push(b'\n');
        let mut out = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let wrote = out.write_all(&text).and_then(|_| out.flush());
        if wrote.is_err() {
            std::process::exit(0);
        }
    }

    pub fn reply(&self, id: &Value, result: RpcResult) {
        match result {
            Ok(result) => self.line(&json!({ "id": id, "result": result })),
            Err(e) => {
                self.line(&json!({ "id": id, "error": { "code": e.code, "message": e.message } }))
            }
        }
    }

    pub fn event(&self, event: &str, params: Value) {
        self.line(&json!({ "event": event, "params": params }));
    }
}

pub struct Params<'a>(pub &'a Value);

impl<'a> Params<'a> {
    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    pub fn first(&self, keys: &[&str]) -> Option<&'a Value> {
        keys.iter().find_map(|key| self.get(key))
    }

    pub fn str(&self, key: &str) -> Result<&'a str, RpcError> {
        self.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::params(format!("`{key}` must be a string")))
    }

    pub fn opt_str(&self, key: &str) -> Option<&'a str> {
        self.get(key).and_then(Value::as_str)
    }

    pub fn f64(&self, key: &str) -> Result<f64, RpcError> {
        self.get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| RpcError::params(format!("`{key}` must be a number")))
    }

    pub fn opt_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_f64)
    }

    pub fn i64(&self, key: &str) -> Result<i64, RpcError> {
        self.get(key)
            .and_then(Value::as_i64)
            .ok_or_else(|| RpcError::params(format!("`{key}` must be an integer")))
    }

    pub fn usize(&self, key: &str) -> Result<usize, RpcError> {
        self.get(key)
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .ok_or_else(|| RpcError::params(format!("`{key}` must be a non-negative integer")))
    }

    pub fn opt_usize(&self, key: &str) -> Option<usize> {
        self.get(key).and_then(Value::as_u64).map(|v| v as usize)
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn usize_list(&self, key: &str) -> Result<Option<Vec<usize>>, RpcError> {
        let Some(v) = self.get(key) else {
            return Ok(None);
        };
        let arr = v
            .as_array()
            .ok_or_else(|| RpcError::params(format!("`{key}` must be an array of integers")))?;
        arr.iter()
            .map(|x| {
                x.as_u64().map(|n| n as usize).ok_or_else(|| {
                    RpcError::params(format!("`{key}` must be an array of non-negative integers"))
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub fn point(&self, key: &str) -> Result<[f64; 2], RpcError> {
        let v = self
            .get(key)
            .ok_or_else(|| RpcError::params(format!("`{key}` is required")))?;
        point(v).ok_or_else(|| RpcError::params(format!("`{key}` must be [x, y] or {{ x, y }}")))
    }

    pub fn rect(&self, key: &str) -> Result<[f64; 4], RpcError> {
        let v = self
            .get(key)
            .ok_or_else(|| RpcError::params(format!("`{key}` is required")))?;
        xywh(v).ok_or_else(|| {
            RpcError::params(format!("`{key}` must be [x, y, w, h] or {{ x, y, w, h }}"))
        })
    }

    pub fn rects(&self, key: &str) -> Result<Vec<[f64; 4]>, RpcError> {
        let v = self
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| RpcError::params(format!("`{key}` must be an array of [x, y, w, h]")))?;
        v.iter()
            .map(|r| {
                xywh(r).ok_or_else(|| {
                    RpcError::params(format!("`{key}` must be an array of [x, y, w, h]"))
                })
            })
            .collect()
    }

    pub fn color(&self, key: &str) -> Option<[f64; 3]> {
        color(self.get(key)?)
    }

    pub fn strokes(&self, key: &str) -> Result<Vec<Vec<[f64; 2]>>, RpcError> {
        let bad = || {
            RpcError::params(format!(
                "`{key}` must be an array of strokes of [x, y] points"
            ))
        };
        let v = self.get(key).and_then(Value::as_array).ok_or_else(bad)?;
        v.iter()
            .map(|s| {
                s.as_array()
                    .ok_or_else(bad)
                    .and_then(|pts| pts.iter().map(|p| point(p).ok_or_else(bad)).collect())
            })
            .collect()
    }
}

pub fn point(v: &Value) -> Option<[f64; 2]> {
    if let Some(o) = v.as_object() {
        return Some([o.get("x")?.as_f64()?, o.get("y")?.as_f64()?]);
    }
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

pub fn xywh(v: &Value) -> Option<[f64; 4]> {
    let (x, y, w, h) = if let Some(o) = v.as_object() {
        (
            o.get("x")?.as_f64()?,
            o.get("y")?.as_f64()?,
            o.get("w").or_else(|| o.get("width"))?.as_f64()?,
            o.get("h").or_else(|| o.get("height"))?.as_f64()?,
        )
    } else {
        let a = v.as_array()?;
        (
            a.first()?.as_f64()?,
            a.get(1)?.as_f64()?,
            a.get(2)?.as_f64()?,
            a.get(3)?.as_f64()?,
        )
    };
    Some([x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h)])
}

pub fn color(v: &Value) -> Option<[f64; 3]> {
    if let Some(text) = v.as_str() {
        let hex = text.trim().strip_prefix('#')?;
        let digits: Vec<u8> = match hex.len() {
            3 | 4 => hex.bytes().take(3).flat_map(|b| [b, b]).collect(),
            6 | 8 => hex.bytes().take(6).collect(),
            _ => return None,
        };
        let mut c = [0.0; 3];
        for (i, slot) in c.iter_mut().enumerate() {
            let pair = std::str::from_utf8(&digits[i * 2..i * 2 + 2]).ok()?;
            *slot = f64::from(u8::from_str_radix(pair, 16).ok()?) / 255.0;
        }
        return Some(c);
    }
    let a = v.as_array()?;
    if a.len() < 3 {
        return None;
    }
    let mut c = [0.0; 3];
    for (i, slot) in c.iter_mut().enumerate() {
        *slot = a[i].as_f64()?;
    }
    if c.iter().any(|v| *v > 1.0) {
        for v in &mut c {
            *v /= 255.0;
        }
    }
    Some(c.map(|v| v.clamp(0.0, 1.0)))
}

pub fn index_of(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

pub fn rect_json(r: reader_core::Rect) -> Value {
    if r.is_empty() {
        return json!([r.x0.min(r.x1), r.y0.min(r.y1), 0.0, 0.0]);
    }
    json!([
        round(r.x0),
        round(r.y0),
        round(r.width()),
        round(r.height())
    ])
}

pub fn corners_json(r: [f32; 4]) -> Value {
    let (x0, y0, x1, y1) = (
        r[0].min(r[2]),
        r[1].min(r[3]),
        r[0].max(r[2]),
        r[1].max(r[3]),
    );
    json!([round(x0), round(y0), round(x1 - x0), round(y1 - y0)])
}

pub fn round(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}
