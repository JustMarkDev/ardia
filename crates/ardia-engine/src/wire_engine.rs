use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;

#[derive(Clone, Copy)]
pub(crate) enum WireTarget {
    Engine,
    Profile(EngineProfileId),
    Tab(EngineTabId),
}

pub(crate) trait WireTransport {
    const DESKTOP_WIRE: bool;

    fn wire_sync(&self, target: WireTarget, request: Value) -> EngineResult<Value>;

    fn wire_window_profile_sync(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
        request: Value,
    ) -> EngineResult<Value>;

    fn wire_async<R: Send + 'static>(
        &self,
        target: WireTarget,
        request: Value,
        decode: impl FnOnce(Value) -> EngineResult<R> + Send + 'static,
    ) -> Reply<R>;

    fn wire_validate_container(&self, container: &str) -> EngineResult<()>;

    fn wire_sync_typed<R: DeserializeOwned>(
        &self,
        target: WireTarget,
        op: &str,
        request: Value,
    ) -> EngineResult<R> {
        typed(self.wire_sync(target, request)?, op, Self::DESKTOP_WIRE)
    }

    fn wire_async_field<R: DeserializeOwned + Send + 'static>(
        &self,
        target: WireTarget,
        op: &'static str,
        key: &'static str,
        request: Value,
    ) -> Reply<R> {
        let desktop = Self::DESKTOP_WIRE;
        self.wire_async(target, request, move |answer| {
            field(&answer, key, op, desktop)
        })
    }
}

pub(crate) fn typed<T: DeserializeOwned>(
    value: Value,
    context: &str,
    with_context: bool,
) -> EngineResult<T> {
    serde_json::from_value(value).map_err(|error| {
        EngineError::BadReply(if with_context {
            format!("{context}: {error}")
        } else {
            error.to_string()
        })
    })
}

pub(crate) fn field<T: DeserializeOwned>(
    value: &Value,
    name: &str,
    context: &str,
    with_context: bool,
) -> EngineResult<T> {
    let inner = value.get(name).cloned().unwrap_or(Value::Null);
    typed(inner, if with_context { context } else { name }, true)
}

#[cfg(target_os = "macos")]
pub(crate) fn typed_mac<T: DeserializeOwned>(value: Value) -> EngineResult<T> {
    typed(value, "", false)
}

pub(crate) fn typed_desktop<T: DeserializeOwned>(op: &str, value: Value) -> EngineResult<T> {
    typed(value, op, true)
}

#[cfg(target_os = "macos")]
pub(crate) fn field_mac<T: DeserializeOwned>(value: &Value, name: &str) -> EngineResult<T> {
    field(value, name, name, false)
}

pub(crate) fn field_desktop<T: DeserializeOwned>(
    op: &str,
    value: &Value,
    name: &str,
) -> EngineResult<T> {
    field(value, name, op, true)
}

#[cfg(target_os = "macos")]
pub(crate) fn checked_container(container: Option<&str>) -> EngineResult<()> {
    match container {
        Some(container) if !crate::types::valid_container_id(container) => {
            Err(EngineError::bad_argument("that is not a container id"))
        }
        _ => Ok(()),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn checked_sleep_seconds(seconds: f64) -> EngineResult<f64> {
    if seconds.is_finite() && seconds >= 0.0 {
        Ok(seconds)
    } else {
        Err(EngineError::bad_argument(
            "sleep time must be a non-negative number",
        ))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn validate_profile_folder(name: &str) -> EngineResult<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        Err(EngineError::bad_argument(
            "a profile is a folder name inside the data folder",
        ))
    } else {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn tab_id(value: Value) -> EngineResult<Option<EngineTabId>> {
    Ok(value.as_u64().and_then(EngineTabId::from_raw))
}

pub(crate) fn kept_by(op: &str, answer: &Value) -> EngineResult<Vec<i32>> {
    let kept = answer
        .get("keptBy")
        .and_then(Value::as_array)
        .ok_or_else(|| EngineError::BadReply(format!("{op} sent no keptBy")))?;
    kept.iter()
        .map(|code| {
            code.as_i64()
                .and_then(|code| i32::try_from(code).ok())
                .ok_or_else(|| EngineError::BadReply(format!("{op} kept by {code}")))
        })
        .collect()
}

pub(crate) fn acknowledged(verb: &str, answer: &Value) -> EngineResult<()> {
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(EngineError::BadReply(format!(
            "{verb} answered without ok: {answer}"
        )))
    }
}

pub(crate) fn decode_cover(answer: &Value, desktop: bool) -> EngineResult<Option<u64>> {
    let covered: bool = field(answer, "covered", "coverPage", desktop)?;
    let cover = if desktop {
        answer
            .get("cover")
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| EngineError::BadReply(format!("coverPage sent cover {answer}")))?
    } else {
        field(answer, "cover", "coverPage", false)?
    };
    Ok((covered && cover > 0).then_some(cover))
}

pub(crate) fn decode_chrome_window_id(answer: Value, desktop: bool) -> EngineResult<i32> {
    if desktop {
        field(&answer, "id", "chromeWindowId", true)
    } else {
        typed(answer, "chromeWindowId", false)
    }
}

pub(crate) fn decode_chrome_command(answer: Value, desktop: bool) -> EngineResult<bool> {
    if desktop {
        answer
            .as_bool()
            .or_else(|| answer.get("ok").and_then(Value::as_bool))
            .ok_or_else(|| EngineError::BadReply(format!("executeChromeCommand answered {answer}")))
    } else {
        typed(answer, "executeChromeCommand", false)
    }
}

pub(crate) fn decode_devtools_result(answer: Value, desktop: bool) -> EngineResult<Value> {
    if desktop {
        answer
            .get("result")
            .cloned()
            .ok_or_else(|| EngineError::BadReply(format!("devToolsCall answered {answer}")))
    } else {
        Ok(answer.get("result").cloned().unwrap_or(Value::Null))
    }
}

pub(crate) fn finite_start(since_ms: Option<f64>) -> EngineResult<()> {
    if since_ms.is_some_and(|since| !since.is_finite()) {
        Err(EngineError::bad_argument(
            "the start time must be a finite number",
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn valid_size(size: Size) -> EngineResult<()> {
    if size.width.is_finite() && size.height.is_finite() && size.width >= 0.0 && size.height >= 0.0
    {
        Ok(())
    } else {
        Err(EngineError::bad_argument(
            "the size must be finite and not negative",
        ))
    }
}

pub(crate) fn cover_value(cover: u64, desktop: bool) -> Value {
    if desktop {
        Value::String(cover.to_string())
    } else {
        json!(cover)
    }
}

macro_rules! delegate_wire_engine_methods {
    () => {
        fn set_page_script(&self, script: Option<&str>) -> EngineResult<()> {
            use crate::wire_engine::{WireTarget::Engine, WireTransport};
            self.wire_sync(Engine, serde_json::json!({ "op": "setPageScript", "script": script }))
                .map(|_| ())
        }

        fn devtools_layout(&self, tab: EngineTabId, size: Size) -> EngineResult<DevToolsLayout> {
            use crate::wire_engine::{WireTarget::Tab, WireTransport, valid_size};
            valid_size(size)?;
            self.wire_sync_typed(
                Tab(tab),
                "devToolsLayout",
                serde_json::json!({ "op": "devToolsLayout", "width": size.width, "height": size.height }),
            )
        }

        fn begin_tracing(&self) -> Reply<bool> {
            use crate::wire_engine::{WireTarget::Engine, WireTransport};
            self.wire_async_field(Engine, "beginTracing", "started", serde_json::json!({ "op": "beginTracing" }))
        }

        fn end_tracing(&self, keep: bool) -> Reply<Option<String>> {
            use crate::wire_engine::{WireTarget::Engine, WireTransport};
            self.wire_async_field(
                Engine,
                "endTracing",
                "path",
                serde_json::json!({ "op": "endTracing", "keep": keep }),
            )
        }

        fn delete_profile(&self, profile: EngineProfileId) -> Reply<bool> {
            use crate::wire_engine::{WireTarget::Profile, WireTransport};
            self.wire_async_field(Profile(profile), "delete", "deleted", serde_json::json!({ "op": "delete" }))
        }

        fn clear_browsing_data(
            &self,
            profile: EngineProfileId,
            kinds: &[BrowsingDataKind],
            since_ms: Option<f64>,
        ) -> Reply<()> {
            use crate::wire_engine::{WireTarget::Profile, WireTransport, finite_start};
            if let Err(error) = finite_start(since_ms) {
                return Reply::err(error);
            }
            self.wire_async(
                Profile(profile),
                serde_json::json!({ "op": "clearBrowsingData", "types": kinds, "sinceMs": since_ms }),
                |_| Ok(()),
            )
        }

        fn clear_container(
            &self,
            profile: EngineProfileId,
            container: &str,
            kinds: &[BrowsingDataKind],
            since_ms: Option<f64>,
            origin: Option<&str>,
        ) -> Reply<()> {
            use crate::wire_engine::{WireTarget::Profile, WireTransport, acknowledged, finite_start};
            let check = if <Self as WireTransport>::DESKTOP_WIRE {
                self.wire_validate_container(container).and_then(|_| finite_start(since_ms))
            } else {
                finite_start(since_ms).and_then(|_| self.wire_validate_container(container))
            };
            if let Err(error) = check {
                return Reply::err(error);
            }
            let desktop = <Self as WireTransport>::DESKTOP_WIRE;
            self.wire_async(
                Profile(profile),
                serde_json::json!({
                    "op": "container_clear", "container": container, "types": kinds,
                    "origin": origin, "since": since_ms,
                }),
                move |answer| if desktop { acknowledged("container_clear", &answer) } else { Ok(()) },
            )
        }

        fn delete_container(&self, profile: EngineProfileId, container: &str) -> Reply<()> {
            use crate::wire_engine::{WireTarget::Profile, WireTransport, acknowledged};
            if let Err(error) = self.wire_validate_container(container) {
                return Reply::err(error);
            }
            let desktop = <Self as WireTransport>::DESKTOP_WIRE;
            self.wire_async(
                Profile(profile),
                serde_json::json!({ "op": "container_delete", "container": container }),
                move |answer| if desktop { acknowledged("container_delete", &answer) } else { Ok(()) },
            )
        }

        fn unload_idle_profile(&self, profile: EngineProfileId) -> EngineResult<String> {
            use crate::wire_engine::{WireTarget::Profile, WireTransport};
            self.wire_sync_typed(
                Profile(profile),
                "unloadIdleProfile",
                serde_json::json!({ "op": "unloadIdleProfile" }),
            )
        }

        fn chrome_window_id(&self, window: EngineWindowId, profile: EngineProfileId) -> EngineResult<i32> {
            use crate::wire_engine::{WireTransport, decode_chrome_window_id};
            let answer = self.wire_window_profile_sync(
                window,
                profile,
                serde_json::json!({ "op": "chromeWindowId", "profile": profile }),
            )?;
            decode_chrome_window_id(answer, <Self as WireTransport>::DESKTOP_WIRE)
        }

        fn execute_chrome_command(
            &self,
            window: EngineWindowId,
            command: i32,
            profile: EngineProfileId,
        ) -> EngineResult<bool> {
            use crate::wire_engine::{WireTransport, decode_chrome_command};
            let answer = self.wire_window_profile_sync(
                window,
                profile,
                serde_json::json!({ "op": "executeChromeCommand", "command": command, "profile": profile }),
            )?;
            decode_chrome_command(answer, <Self as WireTransport>::DESKTOP_WIRE)
        }

        fn cover_page(&self, tab: EngineTabId, keep_shape: bool) -> Reply<Option<u64>> {
            use crate::wire_engine::{WireTarget::Tab, WireTransport, decode_cover};
            let desktop = <Self as WireTransport>::DESKTOP_WIRE;
            self.wire_async(
                Tab(tab),
                serde_json::json!({ "op": "coverPage", "keepShape": keep_shape }),
                move |answer| decode_cover(&answer, desktop),
            )
        }

        fn uncover_page(&self, tab: EngineTabId, cover: u64, fade: bool) -> EngineResult<()> {
            use crate::wire_engine::{WireTarget::Tab, WireTransport, cover_value};
            if cover == 0 {
                return Err(EngineError::bad_argument("uncover needs the cover it lifts"));
            }
            let cover = cover_value(cover, <Self as WireTransport>::DESKTOP_WIRE);
            self.wire_sync(Tab(tab), serde_json::json!({ "op": "uncoverPage", "cover": cover, "fade": fade }))
                .map(|_| ())
        }

        fn enter_pip(&self, tab: EngineTabId, click_time: f64) -> Reply<PipEntry> {
            use crate::wire_engine::{WireTarget::Tab, WireTransport, typed};
            if !click_time.is_finite() {
                return Reply::err(EngineError::bad_argument("the click time must be a finite number"));
            }
            let desktop = <Self as WireTransport>::DESKTOP_WIRE;
            self.wire_async(
                Tab(tab),
                serde_json::json!({ "op": "enterPip", "clickTime": click_time }),
                move |answer| typed(answer, "enterPip", desktop),
            )
        }

        fn devtools_call(
            &self,
            tab: EngineTabId,
            method: &str,
            params: Option<Value>,
            timeout: std::time::Duration,
        ) -> Reply<Value> {
            use crate::wire_engine::{WireTarget::Tab, WireTransport, decode_devtools_result};
            if method.is_empty() || timeout.is_zero() {
                return Reply::err(EngineError::bad_argument(
                    "a DevTools call needs a method and a timeout",
                ));
            }
            let desktop = <Self as WireTransport>::DESKTOP_WIRE;
            self.wire_async(
                Tab(tab),
                serde_json::json!({
                    "op": "devToolsCall", "method": method, "params": params,
                    "timeoutSeconds": timeout.as_secs_f64(),
                }),
                move |answer| decode_devtools_result(answer, desktop),
            )
        }
    };
}

pub(crate) use delegate_wire_engine_methods;
