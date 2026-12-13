use base64::Engine as _;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) enum Id {
    Tab,
    Window,
    Profile,
}

const COMMAND_IDS: &[(&str, Id)] = &[
    ("tab", Id::Tab),
    ("source", Id::Tab),
    ("capturer", Id::Tab),
    ("opener", Id::Tab),
    ("home", Id::Window),
    ("profile", Id::Profile),
];

pub(super) fn typed<R: DeserializeOwned>(op: &str, value: Value) -> EngineResult<R> {
    serde_json::from_value(value).map_err(|e| EngineError::BadReply(format!("{op}: {e}")))
}

fn field<R: DeserializeOwned>(op: &str, value: &Value, name: &str) -> EngineResult<R> {
    typed(op, value.get(name).cloned().unwrap_or(Value::Null))
}

fn payload_of(command: &impl Serialize) -> EngineResult<Value> {
    serde_json::to_value(command).map_err(|e| EngineError::bad_argument(e.to_string()))
}

fn op(name: &str) -> Value {
    json!({ "op": name })
}

fn kept_by(op: &str, answer: &Value) -> EngineResult<Vec<i32>> {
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

fn is_private_of(name: &str, original: &str) -> bool {
    name.split_once('@').is_some_and(|(_, of)| of == original)
}

fn opened_tab(answer: &Value) -> Result<bool, String> {
    match answer.get("tab") {
        _ if answer.is_null() => Ok(false),
        Some(Value::Null) => Ok(false),
        Some(tab) if tab.as_i64().is_some_and(|tab| i32::try_from(tab).is_ok()) => Ok(true),
        _ => Err(format!("opening a tab answered {answer}")),
    }
}

fn unsupported_as<R>(answer: EngineResult<R>, fallback: impl FnOnce() -> R) -> EngineResult<R> {
    match answer {
        Err(EngineError::Unsupported(_)) => Ok(fallback()),
        other => other,
    }
}

impl DesktopState {
    fn wire_id(&self, id: Id, value: &Value) -> EngineResult<Value> {
        if value.is_null() {
            return Ok(Value::Null);
        }
        let raw = value
            .as_u64()
            .ok_or_else(|| EngineError::bad_argument("an engine id must be a number"))?;
        let unknown = || EngineError::bad_argument("an engine id can't be zero");
        Ok(match id {
            Id::Tab => json!(
                self.tab(EngineTabId::from_raw(raw).ok_or_else(unknown)?)?
                    .key
            ),
            Id::Window => json!(
                self.window(EngineWindowId::from_raw(raw).ok_or_else(unknown)?)?
                    .native
                    .to_string()
            ),
            Id::Profile => {
                json!(self.profile(EngineProfileId::from_raw(raw).ok_or_else(unknown)?)?)
            }
        })
    }

    pub(super) fn wire(&self, mut payload: Value, fields: &[(&str, Id)]) -> EngineResult<Value> {
        for (name, id) in fields {
            if let Some(value) = payload.get(*name) {
                let wired = self.wire_id(*id, value)?;
                payload[*name] = wired;
            }
        }
        Ok(payload)
    }

    fn key_of(&self, tab: EngineTabId) -> EngineResult<String> {
        Ok(self.tab(tab)?.key.clone())
    }

    fn tab_named(&self, key: &Value) -> Option<EngineTabId> {
        key.as_str().and_then(|key| self.keys.get(key).copied())
    }
}

type Target = EngineResult<(Value, u64)>;

impl<T: DesktopTransport> DesktopEngine<T> {
    fn require_ops(&self) -> EngineResult<()> {
        self.require_host("run that engine operation")?;
        if self.transport.speaks_v2() {
            Ok(())
        } else {
            Err(EngineError::Unsupported(
                "run that operation: it needs a v2 engine",
            ))
        }
    }

    fn now(&self, verb: &str, target: Target) -> EngineResult<Value> {
        self.require_ops()?;
        let (payload, window) = target?;
        self.sync(verb, payload, window)
    }

    fn later<R: Send + 'static>(
        &self,
        verb: &str,
        target: Target,
        decode: impl FnOnce(Value) -> EngineResult<R> + Send + 'static,
    ) -> Reply<R> {
        self.later_answer(verb, target, |answer| answer.and_then(decode))
    }

    fn later_answer<R: Send + 'static>(
        &self,
        verb: &str,
        target: Target,
        finish: impl FnOnce(EngineResult<Value>) -> EngineResult<R> + Send + 'static,
    ) -> Reply<R> {
        let prepared = self.on_owner().and_then(|_| self.require_ops()).and(target);
        self.send_later(verb, prepared, finish)
    }

    fn later_on_any_engine<R: Send + 'static>(
        &self,
        verb: &str,
        target: Target,
        decode: impl FnOnce(Value) -> EngineResult<R> + Send + 'static,
    ) -> Reply<R> {
        let prepared = self
            .on_owner()
            .and_then(|_| self.require_host("run that engine operation"))
            .and(target);
        self.send_later(verb, prepared, |answer| answer.and_then(decode))
    }

    fn send_later<R: Send + 'static>(
        &self,
        verb: &str,
        prepared: Target,
        finish: impl FnOnce(EngineResult<Value>) -> EngineResult<R> + Send + 'static,
    ) -> Reply<R> {
        let (payload, window) = match prepared {
            Ok(target) => target,
            Err(error) => return Reply::err(error),
        };
        let (responder, reply) = Reply::channel();
        self.transport.host_call(
            verb,
            &payload,
            window,
            Box::new(move |answer| responder.send(finish(answer))),
        );
        reply
    }

    fn engine_target(&self, payload: Value) -> Target {
        let payload = self.shared.state.lock().wire(payload, COMMAND_IDS)?;
        Ok((payload, 0))
    }

    fn profile_target(&self, profile: EngineProfileId, payload: Value) -> Target {
        let state = self.shared.state.lock();
        let mut payload = state.wire(payload, COMMAND_IDS)?;
        payload["profile"] = json!(state.profile(profile)?);
        Ok((payload, 0))
    }

    fn window_target(&self, window: EngineWindowId, payload: Value) -> Target {
        let state = self.shared.state.lock();
        let native = state.window(window)?.native;
        Ok((state.wire(payload, COMMAND_IDS)?, native))
    }

    fn tab_target(&self, tab: EngineTabId, payload: Value) -> Target {
        let state = self.shared.state.lock();
        let entry = state.live_tab(tab)?;
        let native = entry
            .window
            .and_then(|w| state.windows.get(&w))
            .map_or(0, |w| w.native);
        let key = entry.key.clone();
        let mut payload = state.wire(payload, COMMAND_IDS)?;
        payload["key"] = json!(key);
        Ok((payload, native))
    }

    pub(super) fn query_op(&self, query: EngineQuery) -> EngineResult<Value> {
        self.now("engine.op", self.engine_target(payload_of(&query)?))
    }

    pub(super) fn set_page_script_op(&self, script: Option<&str>) -> EngineResult<()> {
        let mut payload = op("setPageScript");
        payload["script"] = json!(script);
        self.now("engine.op", self.engine_target(payload))
            .map(|_| ())
    }

    pub(super) fn global_op(&self, command: GlobalCommand) -> EngineResult<()> {
        let settles = command.settles();
        self.now("engine.op", self.engine_target(payload_of(&command)?))?;
        if let Some(prompt) = settles {
            self.shared.bus.settle_prompt(&prompt);
        }
        Ok(())
    }

    pub(super) fn begin_tracing_op(&self) -> Reply<bool> {
        self.later(
            "engine.op",
            self.engine_target(op("beginTracing")),
            |answer| field("beginTracing", &answer, "started"),
        )
    }

    pub(super) fn end_tracing_op(&self, keep: bool) -> Reply<Option<String>> {
        let mut payload = op("endTracing");
        payload["keep"] = json!(keep);
        self.later("engine.op", self.engine_target(payload), |answer| {
            field("endTracing", &answer, "path")
        })
    }

    pub(super) fn hold_tabs_for_cli_op(&self, holds: &[CliHold]) -> EngineResult<CliHoldsKept> {
        let holds = {
            let state = self.shared.state.lock();
            holds
                .iter()
                .map(|hold| {
                    Ok(json!({ "tab": state.key_of(hold.tab)?, "until": hold.until, "live": hold.live }))
                })
                .collect::<EngineResult<Vec<Value>>>()?
        };
        let mut payload = op("holdTabsForCli");
        payload["holds"] = Value::Array(holds);
        let answer = self.now("engine.op", Ok((payload, 0)))?;
        let kept = field("holdTabsForCli", &answer, "kept")?;
        let state = self.shared.state.lock();
        let marked = answer
            .get("marked")
            .and_then(Value::as_array)
            .map(|keys| keys.iter().filter_map(|key| state.tab_named(key)).collect())
            .unwrap_or_default();
        Ok(CliHoldsKept { kept, marked })
    }

    pub(super) fn off_the_record_op(&self, profile: EngineProfileId) -> Reply<EngineProfileId> {
        let shared = Arc::downgrade(&self.shared);
        let original = match self.shared.state.lock().profile(profile) {
            Ok(name) => name.to_owned(),
            Err(error) => return Reply::err(error),
        };
        self.later(
            "profile.op",
            self.profile_target(profile, op("offTheRecord")),
            move |answer| {
                let name: String = field("offTheRecord", &answer, "profile")?;
                if !is_private_of(&name, &original) {
                    return Err(EngineError::BadReply(format!(
                        "offTheRecord for {original:?} named {name:?}, not one of its private profiles"
                    )));
                }
                let shared = shared.upgrade().ok_or(EngineError::NotStarted)?;
                let id = shared.state.lock().profile_named(&name);
                Ok(id)
            },
        )
    }

    pub(super) fn delete_profile_op(&self, profile: EngineProfileId) -> Reply<bool> {
        self.later(
            "profile.op",
            self.profile_target(profile, op("delete")),
            |answer| field("delete", &answer, "deleted"),
        )
    }

    pub(super) fn profile_info_op(&self, profile: EngineProfileId) -> EngineResult<ProfileInfo> {
        let answer = self.now("profile.op", self.profile_target(profile, op("info")));
        let local = || {
            let state = self.shared.state.lock();
            state.profile(profile).map(|name| ProfileInfo {
                path: profile_folder(name),
                name: name.to_owned(),
                ..ProfileInfo::default()
            })
        };
        match answer {
            Ok(answer) => typed("info", answer),
            Err(EngineError::Unsupported(_)) => local(),
            Err(error) => Err(error),
        }
    }

    pub(super) fn profile_command_op(
        &self,
        profile: EngineProfileId,
        command: ProfileCommand,
    ) -> EngineResult<()> {
        self.now(
            "profile.op",
            self.profile_target(profile, payload_of(&command)?),
        )
        .map(|_| ())
    }

    pub(super) fn load_component_extension_op(
        &self,
        profile: EngineProfileId,
        path: &str,
    ) -> Reply<Option<String>> {
        let mut payload = op("loadComponentExtension");
        payload["path"] = json!(path);
        self.later_on_any_engine(
            "profile.op",
            self.profile_target(profile, payload),
            |answer| {
                if answer.is_null() {
                    return Ok(None);
                }
                field("loadComponentExtension", &answer, "id")
            },
        )
    }

    pub(super) fn sleep_idle_profile_op(
        &self,
        profile: EngineProfileId,
        hosted_tabs: &[EngineTabId],
    ) -> EngineResult<Option<String>> {
        let keys = {
            let state = self.shared.state.lock();
            hosted_tabs
                .iter()
                .map(|tab| state.key_of(*tab))
                .collect::<EngineResult<Vec<String>>>()?
        };
        let mut payload = op("sleepIdleProfile");
        payload["tabs"] = json!(keys);
        typed(
            "sleepIdleProfile",
            self.now("profile.op", self.profile_target(profile, payload))?,
        )
    }

    pub(super) fn unload_idle_profile_op(&self, profile: EngineProfileId) -> EngineResult<String> {
        typed(
            "unloadIdleProfile",
            self.now(
                "profile.op",
                self.profile_target(profile, op("unloadIdleProfile")),
            )?,
        )
    }

    pub(super) fn fetch_icon_op(
        &self,
        profile: EngineProfileId,
        url: &str,
        max_bytes: usize,
    ) -> Reply<Option<Vec<u8>>> {
        let mut payload = op("fetchIcon");
        payload["url"] = json!(url);
        payload["maxBytes"] = json!(max_bytes);
        self.later(
            "profile.op",
            self.profile_target(profile, payload),
            move |answer| {
                if !field::<bool>("fetchIcon", &answer, "bytes")? {
                    return Ok(None);
                }
                let data: String = field("fetchIcon", &answer, "data")?;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data.as_bytes())
                    .map_err(|e| EngineError::BadReply(format!("fetchIcon: {e}")))?;
                if bytes.len() > max_bytes {
                    return Err(EngineError::BadReply(format!(
                        "fetchIcon sent {} bytes, over the {max_bytes} asked for",
                        bytes.len()
                    )));
                }
                Ok(Some(bytes))
            },
        )
    }

    pub(super) fn clear_browsing_data_op(
        &self,
        profile: EngineProfileId,
        kinds: &[BrowsingDataKind],
        since_ms: Option<f64>,
    ) -> Reply<()> {
        if since_ms.is_some_and(|since| !since.is_finite()) {
            return Reply::err(EngineError::bad_argument(
                "the start time must be a finite number",
            ));
        }
        let mut payload = op("clearBrowsingData");
        payload["types"] = json!(kinds);
        payload["sinceMs"] = json!(since_ms);
        self.later("profile.op", self.profile_target(profile, payload), |_| {
            Ok(())
        })
    }

    pub(super) fn clear_container_op(
        &self,
        profile: EngineProfileId,
        container: &str,
        kinds: &[BrowsingDataKind],
        since_ms: Option<f64>,
        origin: Option<&str>,
    ) -> Reply<()> {
        if since_ms.is_some_and(|since| !since.is_finite()) {
            return Reply::err(EngineError::bad_argument(
                "the start time must be a finite number",
            ));
        }
        let payload = json!({
            "op": "container_clear",
            "container": container,
            "types": kinds,
            "since": since_ms,
            "origin": origin,
        });
        self.later(
            "profile.op",
            self.profile_target(profile, payload),
            |answer| super::acknowledged("container_clear", &answer),
        )
    }

    pub(super) fn delete_container_op(
        &self,
        profile: EngineProfileId,
        container: &str,
    ) -> Reply<()> {
        let payload = json!({ "op": "container_delete", "container": container });
        self.later(
            "profile.op",
            self.profile_target(profile, payload),
            |answer| super::acknowledged("container_delete", &answer),
        )
    }

    pub(super) fn window_op_command(
        &self,
        window: EngineWindowId,
        command: WindowCommand,
    ) -> EngineResult<()> {
        self.now(
            "window.op",
            self.window_target(window, payload_of(&command)?),
        )
        .map(|_| ())
    }

    fn open_by_op(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
        foreground: bool,
        payload: Value,
    ) -> EngineResult<Option<EngineTabId>> {
        self.on_owner()?;
        self.require_ops()?;
        let (tab, key, payload, native) = {
            let mut state = self.shared.state.lock();
            let native = state.window(window)?.native;
            state.profile(profile)?;
            let mut payload = state.wire(payload, COMMAND_IDS)?;
            let (tab, key) = state.open(window, profile, foreground);
            payload["key"] = json!(key);
            (tab, key, payload, native)
        };
        let answer = self.sync("window.op", payload, native);
        let opened = match &answer {
            Ok(answer) => opened_tab(answer),
            Err(EngineError::BadReply(problem)) => Err(problem.clone()),
            Err(_) => Ok(false),
        };
        if !matches!(opened, Ok(true)) {
            let key = {
                let mut state = self.shared.state.lock();
                let key = state.tabs.remove(&tab).map(|entry| entry.key);
                if let Some(key) = &key {
                    state.keys.remove(key);
                }
                key
            };
            if let (Err(problem), Some(key)) = (&opened, key) {
                self.transport.host_call(
                    "tab.close",
                    &json!({ "key": key }),
                    native,
                    Box::new(quietly("tab.close")),
                );
                return Err(EngineError::BadReply(problem.clone()));
            }
            return answer.map(|_| None);
        }
        match self.shared.settle(tab, answer) {
            Settled::Inserted { .. } => Ok(Some(tab)),
            Settled::Release | Settled::Failed => {
                release(&*self.transport, &key, native, None, false);
                Ok(None)
            }
            Settled::Gone => Ok(None),
        }
    }

    pub(super) fn open_extension_view_op(
        &self,
        window: EngineWindowId,
        url: &str,
        profile: EngineProfileId,
        kind: ExtensionViewKind,
    ) -> EngineResult<Option<EngineTabId>> {
        let payload =
            json!({ "op": "openExtensionView", "url": url, "profile": profile, "kind": kind });
        self.open_by_op(window, profile, true, payload)
    }

    pub(super) fn restore_tab_op(
        &self,
        window: EngineWindowId,
        state: Option<&str>,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>> {
        let payload = json!({ "op": "restoreTab", "state": state, "profile": profile, "foreground": foreground, "container": container });
        self.open_by_op(window, profile, foreground, payload)
    }

    pub(super) fn duplicate_tab_op(
        &self,
        window: EngineWindowId,
        source: EngineTabId,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>> {
        let payload = json!({ "op": "duplicateTab", "source": source, "profile": profile, "foreground": foreground, "container": container });
        self.open_by_op(window, profile, foreground, payload)
    }

    pub(super) fn chrome_window_id_op(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> EngineResult<i32> {
        let payload = json!({ "op": "chromeWindowId", "profile": profile });
        field(
            "chromeWindowId",
            &self.now("window.op", self.window_target(window, payload))?,
            "id",
        )
    }

    pub(super) fn execute_chrome_command_op(
        &self,
        window: EngineWindowId,
        command: i32,
        profile: EngineProfileId,
    ) -> EngineResult<bool> {
        let payload =
            json!({ "op": "executeChromeCommand", "command": command, "profile": profile });
        let answer = self.now("window.op", self.window_target(window, payload))?;
        answer
            .as_bool()
            .or_else(|| answer.get("ok").and_then(Value::as_bool))
            .ok_or_else(|| EngineError::BadReply(format!("executeChromeCommand answered {answer}")))
    }

    pub(super) fn native_view_op(
        &self,
        tab: EngineTabId,
        which: u32,
    ) -> EngineResult<Option<NativeView>> {
        let mut payload = op("nativeView");
        payload["which"] = json!(which);
        let answer = self.now("tab.op", self.tab_target(tab, payload))?;
        if answer.is_null() {
            return Ok(None);
        }
        let handle: String = field("nativeView", &answer, "handle")?;
        let handle = handle
            .parse::<u64>()
            .ok()
            .filter(|handle| *handle != 0)
            .ok_or_else(|| EngineError::BadReply(format!("nativeView sent {handle:?}")))?;
        Ok(Some(NativeView::borrowed(NativeViewHandle(
            handle as usize as *mut c_void,
        ))))
    }

    pub(super) fn tab_query<R: DeserializeOwned>(
        &self,
        tab: EngineTabId,
        payload: Value,
    ) -> EngineResult<R> {
        let name = payload["op"].as_str().unwrap_or("tab.op").to_owned();
        typed(&name, self.now("tab.op", self.tab_target(tab, payload))?)
    }

    pub(super) fn extension_tab_query<R: DeserializeOwned>(
        &self,
        tab: EngineTabId,
        method: &str,
        mut args: Value,
    ) -> EngineResult<R> {
        if self.transport.speaks_v2() {
            args["op"] = json!(method);
            return self.tab_query(tab, args);
        }
        self.require_host("run an extension's toolbar action")?;
        let (args, native) = self.tab_call(tab, method, args)?;
        field(method, &self.sync("tab.call", args, native)?, "result")
    }

    pub(super) fn prompt_op<R: DeserializeOwned>(
        &self,
        tab: EngineTabId,
        name: &str,
    ) -> EngineResult<Option<R>> {
        self.shared.state.lock().tab(tab)?;
        unsupported_as(self.tab_query(tab, op(name)), || None)
    }

    pub(super) fn tab_op_command(&self, tab: EngineTabId, command: TabCommand) -> EngineResult<()> {
        self.now("tab.op", self.tab_target(tab, payload_of(&command)?))
            .map(|_| ())
    }

    pub(super) fn tab_action_op(&self, tab: EngineTabId, action: TabAction) -> EngineResult<bool> {
        let answer = self.now("tab.op", self.tab_target(tab, payload_of(&action)?))?;
        answer
            .as_bool()
            .ok_or_else(|| EngineError::BadReply(format!("a tab action answered {answer}")))
    }

    pub(super) fn sleep_if_unused_op(
        &self,
        tab: EngineTabId,
        seconds: f64,
    ) -> EngineResult<Vec<i32>> {
        if !(seconds.is_finite() && seconds >= 0.0) {
            return Err(EngineError::bad_argument(
                "sleep time must be a non-negative number",
            ));
        }
        let mut payload = op("sleepIfUnused");
        payload["seconds"] = json!(seconds);
        let answer = self.now("tab.op", self.tab_target(tab, payload));
        match answer {
            Ok(answer) => kept_by("sleepIfUnused", &answer),
            Err(EngineError::Unsupported(_)) => self.sleep_if_hidden(tab, seconds),
            Err(error) => Err(error),
        }
    }

    pub(super) fn cover_page_op(&self, tab: EngineTabId, keep_shape: bool) -> Reply<Option<u64>> {
        let mut payload = op("coverPage");
        payload["keepShape"] = json!(keep_shape);
        self.later("tab.op", self.tab_target(tab, payload), |answer| {
            let covered: bool = field("coverPage", &answer, "covered")?;
            let cover = answer
                .get("cover")
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or_else(|| EngineError::BadReply(format!("coverPage sent cover {answer}")))?;
            Ok((covered && cover > 0).then_some(cover))
        })
    }

    pub(super) fn uncover_page_op(
        &self,
        tab: EngineTabId,
        cover: u64,
        fade: bool,
    ) -> EngineResult<()> {
        if cover == 0 {
            return Err(EngineError::bad_argument(
                "uncover needs the cover it lifts",
            ));
        }
        let payload = json!({ "op": "uncoverPage", "cover": cover.to_string(), "fade": fade });
        self.now("tab.op", self.tab_target(tab, payload))
            .map(|_| ())
    }

    pub(super) fn ask_before_leaving_op(&self, tab: EngineTabId) -> Reply<bool> {
        if let Err(error) = self.shared.state.lock().tab(tab) {
            return Reply::err(error);
        }
        if !self.transport.has_host_calls() || !self.transport.speaks_v2() {
            return Reply::ok(true);
        }
        self.later_answer(
            "tab.op",
            self.tab_target(tab, op("askBeforeLeaving")),
            |answer| {
                unsupported_as(
                    answer.and_then(|answer| field("askBeforeLeaving", &answer, "leave")),
                    || true,
                )
            },
        )
    }

    pub(super) fn enter_pip_op(&self, tab: EngineTabId, click_time: f64) -> Reply<PipEntry> {
        if !click_time.is_finite() {
            return Reply::err(EngineError::bad_argument(
                "the click time must be a finite number",
            ));
        }
        let mut payload = op("enterPip");
        payload["clickTime"] = json!(click_time);
        self.later("tab.op", self.tab_target(tab, payload), |answer| {
            typed("enterPip", answer)
        })
    }

    pub(super) fn devtools_call_op(
        &self,
        tab: EngineTabId,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Reply<Value> {
        if method.is_empty() || timeout.is_zero() {
            return Reply::err(EngineError::bad_argument(
                "a DevTools call needs a method and a timeout",
            ));
        }
        let payload = json!({ "op": "devToolsCall", "method": method, "params": params, "timeoutSeconds": timeout.as_secs_f64() });
        self.later("tab.op", self.tab_target(tab, payload), |answer| {
            answer
                .get("result")
                .cloned()
                .ok_or_else(|| EngineError::BadReply(format!("devToolsCall answered {answer}")))
        })
    }

    pub(super) fn devtools_layout_op(
        &self,
        tab: EngineTabId,
        size: Size,
    ) -> EngineResult<DevToolsLayout> {
        if !(size.width.is_finite()
            && size.height.is_finite()
            && size.width >= 0.0
            && size.height >= 0.0)
        {
            return Err(EngineError::bad_argument(
                "the size must be finite and not negative",
            ));
        }
        self.tab_query(
            tab,
            json!({ "op": "devToolsLayout", "width": size.width, "height": size.height }),
        )
    }

    pub(super) fn resolve_password_op(
        &self,
        tab: EngineTabId,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> EngineResult<()> {
        let Some(password) = password else {
            return self.tab_op_command(
                tab,
                TabCommand::ResolvePasswordPrompt {
                    action,
                    username: username.map(str::to_owned),
                },
            );
        };
        self.on_owner()?;
        self.require_ops()?;
        let (key, profile) = {
            let state = self.shared.state.lock();
            let entry = state.live_tab(tab)?;
            let profile = entry
                .info
                .profile
                .map(|profile| state.profile(profile).map(str::to_owned))
                .transpose()?
                .unwrap_or_default();
            (entry.key.clone(), profile)
        };
        #[derive(Serialize)]
        struct Edited<'a> {
            key: &'a str,
            action: PasswordPromptAction,
            username: Option<&'a str>,
            password: &'a str,
        }
        let mut written = zeroize::Zeroizing::new(Vec::with_capacity(
            256 + key.len() + username.map_or(0, str::len) * 6 + password.len() * 6,
        ));
        serde_json::to_writer(
            &mut *written,
            &Edited {
                key: &key,
                action,
                username,
                password,
            },
        )
        .map_err(|e| EngineError::bad_argument(e.to_string()))?;
        let args = zeroize::Zeroizing::new(
            String::from_utf8(std::mem::take(&mut *written))
                .map_err(|e| EngineError::bad_argument(e.to_string()))?,
        );
        let name = ServiceName::new("ac_tab_resolve_password")?;
        let mut reply =
            self.transport
                .engine_call_secret(&name, &profile, ServiceArgs::secret(args)?);
        match reply.try_take() {
            Some(answer) => answer.map(|_| ()),
            None => Err(EngineError::failed(
                "the engine answers ac_tab_resolve_password later; it must answer inline",
            )),
        }
    }

    pub(super) fn attach_app_window_now(
        &self,
        native: NativeWindowHandle,
        content: Option<Rect>,
    ) -> EngineResult<EngineWindowId> {
        self.require_host("attach app windows")?;
        if content.is_some_and(|content| !content.is_valid()) {
            return Err(EngineError::bad_argument(
                "the window's content frame must be finite and not negative",
            ));
        }
        let window = self.attach_window(native)?;
        let (handle, attached) = {
            let state = self.shared.state.lock();
            let entry = state.window(window)?;
            (entry.native, entry.attached)
        };
        if !attached && let Err(error) = self.transport.attach_surface(handle) {
            self.shared.state.lock().windows.remove(&window);
            return Err(error);
        }
        let mut state = self.shared.state.lock();
        if let Some(entry) = state.windows.get_mut(&window) {
            entry.attached = true;
            if content.is_some() {
                entry.content = content;
            }
        }
        Ok(window)
    }

    pub(super) fn detach_app_window_now(&self, window: EngineWindowId) {
        if self.on_owner().is_err() {
            return;
        }
        let handle = {
            let mut state = self.shared.state.lock();
            for tab in state
                .tabs
                .values_mut()
                .filter(|tab| tab.window == Some(window))
            {
                tab.app_places = false;
                tab.invalidate_slot_shown();
            }
            match state.windows.get_mut(&window) {
                Some(entry) if entry.attached => {
                    entry.attached = false;
                    entry.native
                }
                _ => return,
            }
        };
        self.transport.detach_surface(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Host {
        v2: bool,
        calls: Mutex<Vec<(String, Value, u64)>>,
        answers: Mutex<HashMap<String, Value>>,
        attached: Mutex<Vec<u64>>,
        detached: Mutex<Vec<u64>>,
        sink: Mutex<Option<Sink>>,
        close_also: Mutex<Option<String>>,
        stopped: std::sync::atomic::AtomicBool,
        answers_later: Mutex<Vec<String>>,
        held: Mutex<Vec<(Done, Value)>>,
    }

    impl Host {
        fn answer_held(&self) {
            let held = std::mem::take(&mut *self.held.lock());
            for (done, answer) in held {
                done(Ok(answer));
            }
        }
    }

    struct Fake(Arc<Host>);

    impl DesktopTransport for Fake {
        fn backend(&self) -> EngineBackend {
            EngineBackend::Linux
        }

        fn has_host_calls(&self) -> bool {
            true
        }

        fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
            if self.0.stopped.load(Ordering::Acquire) {
                return done(Err(EngineError::NotStarted));
            }
            self.0
                .calls
                .lock()
                .push((verb.to_owned(), args.clone(), window));
            if verb == "tab.close"
                && let Some(other) = self.0.close_also.lock().take()
            {
                let sink = self.0.sink.lock().clone();
                if let Some(sink) = sink {
                    sink(
                        "tab",
                        HostPayload::Json(
                            &json!({ "key": other, "name": "windowClose" }).to_string(),
                        ),
                    );
                }
            }
            let op = args.get("op").and_then(Value::as_str).unwrap_or_default();
            let answer = self
                .0
                .answers
                .lock()
                .get(&format!("{verb} {op}"))
                .cloned()
                .unwrap_or_else(|| match verb {
                    "tab.create" => json!({ "tab": 7 }),
                    _ => json!({ "ok": true }),
                });
            if self
                .0
                .answers_later
                .lock()
                .contains(&format!("{verb} {op}"))
            {
                self.0.held.lock().push((done, answer));
                return;
            }
            match answer.get("error").and_then(Value::as_str) {
                Some(message) => done(Err(host_reply_error(EngineError::Service {
                    service: verb.into(),
                    message: message.into(),
                }))),
                None => done(Ok(answer)),
            }
        }

        fn engine_call(&self, name: &ServiceName, profile: &str, _: ServiceArgs) -> Reply<Value> {
            self.0
                .calls
                .lock()
                .push((name.as_str().into(), json!({ "profile": profile }), 0));
            Reply::ok(json!({ "ok": true }))
        }

        fn engine_call_secret(
            &self,
            name: &ServiceName,
            profile: &str,
            _: ServiceArgs,
        ) -> Reply<SecretValue> {
            self.0
                .calls
                .lock()
                .push((name.as_str().into(), json!({ "profile": profile }), 0));
            Reply::ok(SecretValue::new(json!({ "ok": true })))
        }

        fn install_sink(&self, sink: Sink) -> EngineResult<()> {
            *self.0.sink.lock() = Some(sink);
            Ok(())
        }

        fn abandon_host_calls(&self) {}

        fn cancel_service_calls(&self) {}

        fn attach_surface(&self, window_handle: u64) -> EngineResult<()> {
            self.0.attached.lock().push(window_handle);
            Ok(())
        }

        fn detach_surface(&self, window_handle: u64) {
            self.0.detached.lock().push(window_handle);
        }

        fn speaks_v2(&self) -> bool {
            self.0.v2
        }

        fn stop(&self) {
            self.0.stopped.store(true, Ordering::Release);
        }
    }

    struct Setup {
        host: Arc<Host>,
        engine: DesktopEngine<Fake>,
        window: EngineWindowId,
        profile: EngineProfileId,
        tab: EngineTabId,
    }

    const WINDOW: u64 = 0x5000;

    fn setup(v2: bool) -> Setup {
        let host = Arc::new(Host {
            v2,
            ..Host::default()
        });
        let engine = DesktopEngine::new(Fake(host.clone())).unwrap();
        engine.run_with_args(&[]).unwrap();
        let window = engine
            .attach_app_window(
                NativeWindowHandle(WINDOW as usize as *mut c_void),
                Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            )
            .unwrap();
        let profile = engine.load_profile("Work").block().unwrap();
        let tab = engine
            .open_tab(
                window,
                OpenTab {
                    url: "https://a.test/".into(),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        host.calls.lock().clear();
        Setup {
            host,
            engine,
            window,
            profile,
            tab,
        }
    }

    fn answer(host: &Host, call: &str, value: Value) {
        host.answers.lock().insert(call.into(), value);
    }

    fn last(host: &Host) -> (String, Value, u64) {
        host.calls.lock().last().cloned().expect("a host call")
    }

    fn key_of(setup: &Setup) -> String {
        setup
            .engine
            .shared
            .state
            .lock()
            .tab(setup.tab)
            .unwrap()
            .key
            .clone()
    }

    #[test]
    fn a_v1_engine_gets_no_op_verbs() {
        let s = setup(false);
        assert!(matches!(
            s.engine.query(EngineQuery::PictureInPictureCloses),
            Err(EngineError::Unsupported(_))
        ));
        assert!(matches!(
            s.engine
                .global(GlobalCommand::SetVideoUpscaling { enabled: true }),
            Err(EngineError::Unsupported(_))
        ));
        assert!(matches!(
            s.engine
                .tab_command(s.tab, TabCommand::SetZoom { factor: 1.5 }),
            Err(EngineError::Unsupported(_))
        ));
        assert!(s.engine.ask_before_leaving(s.tab).block().unwrap());
        assert_eq!(s.engine.profile_info(s.profile).unwrap().name, "Work");
        assert!(s.host.calls.lock().is_empty(), "nothing went to the host");
    }

    #[test]
    fn a_v1_engine_is_asked_to_load_the_bundled_content_blocker() {
        let s = setup(false);
        answer(
            &s.host,
            "profile.op loadComponentExtension",
            json!({ "id": "blockjmkbacgjkknlgpkjjiijinjdanf" }),
        );
        let path = r"C:\Program Files\Ardia\Resources\Extensions\ublock";
        assert_eq!(
            s.engine
                .load_component_extension(s.profile, path)
                .block()
                .unwrap()
                .as_deref(),
            Some("blockjmkbacgjkknlgpkjjiijinjdanf")
        );
        assert_eq!(
            last(&s.host),
            (
                "profile.op".into(),
                json!({ "op": "loadComponentExtension", "path": path, "profile": "Work" }),
                0
            )
        );
        answer(
            &s.host,
            "profile.op loadComponentExtension",
            json!({ "error": "unknown verb" }),
        );
        assert!(
            s.engine
                .load_component_extension(s.profile, path)
                .block()
                .is_err(),
            "an engine that predates the op says so instead of loading nothing quietly"
        );
    }

    #[test]
    fn a_windows_engine_older_than_the_extension_tab_calls_answers_unsupported() {
        let s = setup(false);
        answer(&s.host, "tab.call ", json!({ "error": "unknown method" }));
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        assert!(matches!(
            s.engine.execute_extension_action(s.tab, id),
            Err(EngineError::Unsupported(_))
        ));
        assert!(matches!(
            s.engine.extension_action_states(s.tab, &[id.to_owned()]),
            Err(EngineError::Unsupported(_))
        ));
        assert!(matches!(
            s.engine.side_panel_url(s.tab, id),
            Err(EngineError::Unsupported(_))
        ));
        let methods: Vec<_> = s
            .host
            .calls
            .lock()
            .iter()
            .map(|(verb, args, _)| (verb.clone(), args["method"].clone()))
            .collect();
        assert_eq!(
            methods,
            [
                ("tab.call".to_owned(), json!("executeExtensionAction")),
                ("tab.call".to_owned(), json!("actionStates")),
                ("tab.call".to_owned(), json!("sidePanelUrl")),
            ]
        );
    }

    #[test]
    fn a_cold_profile_answers_the_component_load_once_it_has_loaded() {
        let s = setup(false);
        answer(
            &s.host,
            "profile.op loadComponentExtension",
            json!({ "id": "blockjmkbacgjkknlgpkjjiijinjdanf" }),
        );
        s.host
            .answers_later
            .lock()
            .push("profile.op loadComponentExtension".into());
        let path = r"C:\Ardia\Resources\Extensions\ublock";
        let mut reply = s.engine.load_component_extension(s.profile, path);
        assert!(
            reply.try_take().is_none(),
            "the profile is still loading, so there is no answer yet"
        );
        s.host.answer_held();
        assert_eq!(
            reply.block().unwrap().as_deref(),
            Some("blockjmkbacgjkknlgpkjjiijinjdanf"),
            "the answer that comes after the call returned still reaches the app"
        );
    }

    #[test]
    fn commands_go_out_with_desktop_ids() {
        let s = setup(true);
        let key = key_of(&s);
        s.engine
            .global(GlobalCommand::SetVideoUpscaling { enabled: true })
            .unwrap();
        assert_eq!(
            last(&s.host),
            (
                "engine.op".into(),
                json!({ "op": "setVideoUpscaling", "enabled": true }),
                0
            )
        );
        s.engine
            .window_command(s.window, WindowCommand::SetAutomation { on: true })
            .unwrap();
        assert_eq!(
            last(&s.host),
            (
                "window.op".into(),
                json!({ "op": "setAutomation", "on": true }),
                WINDOW
            )
        );
        answer(&s.host, "tab.op shareThisTabInsteadFor", json!(true));
        assert!(
            s.engine
                .tab_action(s.tab, TabAction::ShareThisTabInsteadFor { capturer: s.tab })
                .unwrap()
        );
        assert_eq!(
            last(&s.host).1,
            json!({ "op": "shareThisTabInsteadFor", "capturer": key, "key": key })
        );
        s.engine
            .tab_command(s.tab, TabCommand::SetZoom { factor: 1.5 })
            .unwrap();
        assert_eq!(
            last(&s.host),
            (
                "tab.op".into(),
                json!({ "op": "setZoom", "factor": 1.5, "key": key }),
                WINDOW
            )
        );
        s.engine
            .profile_command(s.profile, ProfileCommand::WarmSpareRenderer)
            .unwrap();
        assert_eq!(
            last(&s.host).1,
            json!({ "op": "warmSpareRenderer", "profile": "Work" })
        );
        assert!(matches!(
            s.engine.tab_action(
                s.tab,
                TabAction::OpenPopupWindow {
                    home: EngineWindowId::from_raw(999).unwrap(),
                    opener: None
                }
            ),
            Err(EngineError::UnknownWindow(_))
        ));
    }

    #[test]
    fn a_quit_answer_without_an_attempt_never_reaches_the_host() {
        let s = setup(true);
        assert!(matches!(
            s.engine.global(GlobalCommand::AskBeforeTerminating),
            Err(EngineError::Unsupported(_))
        ));
        assert!(matches!(
            s.engine.global(GlobalCommand::AnswerTerminate {
                quit: true,
                attempt: None,
            }),
            Err(EngineError::BadArgument(_))
        ));
        assert!(s.host.calls.lock().is_empty());
    }

    #[test]
    fn a_resynced_password_prompt_can_be_answered() {
        let s = setup(true);
        answer(
            &s.host,
            "tab.op passwordPrompt",
            json!({"state": "save", "origin": "https://a.test", "username": "person", "usernames": []}),
        );
        answer(&s.host, "tab.op resolvePasswordPrompt", json!({"ok": true}));
        let prompt = s.engine.password_prompt(s.tab).unwrap().unwrap();
        assert_ne!(prompt.generation(), 0);
        s.engine
            .resolve_shown_password_prompt(s.tab, &prompt, PasswordPromptAction::Save, None, None)
            .unwrap();
        assert_eq!(last(&s.host).1["op"], "resolvePasswordPrompt");
    }

    #[test]
    fn tabs_opened_by_an_op_join_the_window() {
        let s = setup(true);
        let events = s.engine.subscribe();
        answer(&s.host, "window.op restoreTab", json!({ "tab": 42 }));
        let restored = s
            .engine
            .restore_tab(s.window, Some("state"), s.profile, true, None)
            .unwrap()
            .expect("a restored tab");
        let (verb, args, window) = last(&s.host);
        assert_eq!((verb.as_str(), window), ("window.op", WINDOW));
        assert_eq!(args["profile"], "Work");
        assert_eq!(args["state"], "state");
        let key = args["key"].as_str().unwrap().to_owned();
        assert_eq!(s.engine.tab_info(restored).unwrap().tab_id, 42);
        assert!(events.drain().iter().any(|event| matches!(
            event,
            EngineEvent::TabInserted { tab, window, .. } if *tab == restored && *window == s.window
        )));
        answer(&s.host, "window.op duplicateTab", Value::Null);
        assert_eq!(
            s.engine
                .duplicate_tab(s.window, restored, s.profile, false, None)
                .unwrap(),
            None
        );
        assert_eq!(last(&s.host).1["source"], json!(key));
        assert_eq!(
            s.engine.shared.state.lock().tabs.len(),
            2,
            "a refused duplicate leaves no tab behind"
        );
    }

    #[test]
    fn replies_come_back_as_app_ids() {
        let s = setup(true);
        let key = key_of(&s);
        answer(
            &s.host,
            "engine.op holdTabsForCli",
            json!({ "kept": 1, "marked": [key, "t-unknown"] }),
        );
        let kept = s
            .engine
            .hold_tabs_for_cli(&[CliHold {
                tab: s.tab,
                until: 5.0,
                live: true,
            }])
            .unwrap();
        assert_eq!(kept.kept, 1);
        assert_eq!(kept.marked, vec![s.tab]);
        assert_eq!(last(&s.host).1["holds"][0]["tab"], json!(key));
        answer(
            &s.host,
            "profile.op offTheRecord",
            json!({ "profile": "@Work" }),
        );
        let private = s.engine.off_the_record_profile(s.profile).block().unwrap();
        assert_eq!(
            s.engine.shared.state.lock().profile(private).unwrap(),
            "@Work"
        );
        for wrong in ["Work", "@Other", "Work (private)"] {
            answer(
                &s.host,
                "profile.op offTheRecord",
                json!({ "profile": wrong }),
            );
            assert!(
                s.engine.off_the_record_profile(s.profile).block().is_err(),
                "{wrong} isn't a private profile of Work"
            );
        }
        answer(
            &s.host,
            "profile.op fetchIcon",
            json!({ "bytes": true, "data": "AQID" }),
        );
        assert_eq!(
            s.engine
                .fetch_icon(s.profile, "https://a.test/i.png", 8)
                .block()
                .unwrap(),
            Some(vec![1, 2, 3])
        );
        assert!(
            s.engine
                .fetch_icon(s.profile, "https://a.test/i.png", 2)
                .block()
                .is_err(),
            "an icon over the limit is refused"
        );
        answer(&s.host, "tab.op nativeView", json!({ "handle": "4096" }));
        assert_eq!(
            s.engine
                .native_view_handle(s.tab)
                .unwrap()
                .handle()
                .as_ptr() as usize,
            4096
        );
        answer(&s.host, "tab.op nativeView", json!({ "handle": "0" }));
        assert!(s.engine.native_view_handle(s.tab).is_err());
        answer(
            &s.host,
            "tab.op coverPage",
            json!({ "covered": true, "cover": "18446744073709551615" }),
        );
        assert_eq!(
            s.engine.cover_page(s.tab, true).block().unwrap(),
            Some(u64::MAX)
        );
        s.engine.uncover_page(s.tab, u64::MAX, false).unwrap();
        assert_eq!(last(&s.host).1["cover"], json!("18446744073709551615"));
    }

    #[test]
    fn unsupported_replies_keep_the_v1_answers() {
        let s = setup(true);
        let unsupported = json!({ "error": "unsupported" });
        answer(&s.host, "tab.op askBeforeLeaving", unsupported.clone());
        answer(&s.host, "profile.op info", unsupported.clone());
        answer(&s.host, "tab.op passwordPrompt", unsupported.clone());
        answer(&s.host, "tab.op wakeIfSleeping", unsupported);
        assert!(s.engine.ask_before_leaving(s.tab).block().unwrap());
        assert_eq!(s.engine.profile_info(s.profile).unwrap().name, "Work");
        assert_eq!(s.engine.password_prompt(s.tab).unwrap(), None);
        assert!(!s.engine.wake_if_sleeping(s.tab).unwrap());
        answer(
            &s.host,
            "tab.op askBeforeLeaving",
            json!({ "leave": false }),
        );
        assert!(!s.engine.ask_before_leaving(s.tab).block().unwrap());
    }

    #[test]
    fn app_windows_attach_once_and_detach_when_they_close() {
        let s = setup(true);
        let again = s
            .engine
            .attach_app_window(NativeWindowHandle(WINDOW as usize as *mut c_void), None)
            .unwrap();
        assert_eq!(again, s.window);
        assert_eq!(*s.host.attached.lock(), vec![WINDOW]);
        s.engine
            .window_command(s.window, WindowCommand::ActivateTab { tab: s.tab })
            .unwrap();
        let (verb, args, window) = last(&s.host);
        assert_eq!((verb.as_str(), window), ("tab.show", WINDOW));
        assert_eq!(args["width"], 800.0);
        s.engine.close_window(s.window).unwrap();
        s.engine.detach_app_window(s.window);
        assert_eq!(*s.host.detached.lock(), vec![WINDOW]);
    }

    #[test]
    fn a_tab_that_closes_during_a_window_close_still_lets_the_window_detach() {
        let s = setup(true);
        let second = s
            .engine
            .open_tab(
                s.window,
                OpenTab {
                    url: "https://b.test/".into(),
                    profile: s.profile,
                    foreground: false,
                    container: None,
                },
            )
            .unwrap();
        let second_key = s
            .engine
            .shared
            .state
            .lock()
            .tab(second)
            .unwrap()
            .key
            .clone();
        *s.host.close_also.lock() = Some(second_key);
        s.engine.close_window(s.window).unwrap();
        assert_eq!(*s.host.detached.lock(), vec![WINDOW]);
        assert!(s.engine.shared.state.lock().windows.is_empty());
    }

    #[test]
    fn a_malformed_open_reply_closes_what_the_engine_may_have_opened() {
        let s = setup(true);
        for reply in [
            json!({ "tab": "42" }),
            json!({ "tab": 2_147_483_648_i64 }),
            json!(true),
            json!({ "ok": true }),
        ] {
            answer(&s.host, "window.op restoreTab", reply.clone());
            assert!(
                matches!(
                    s.engine.restore_tab(s.window, None, s.profile, true, None),
                    Err(EngineError::BadReply(_))
                ),
                "{reply} was taken as a tab"
            );
            let (verb, args, _) = last(&s.host);
            assert_eq!(verb, "tab.close");
            assert!(
                !s.engine
                    .shared
                    .state
                    .lock()
                    .keys
                    .contains_key(args["key"].as_str().unwrap())
            );
        }
        answer(&s.host, "window.op restoreTab", json!({ "tab": null }));
        assert_eq!(
            s.engine
                .restore_tab(s.window, None, s.profile, true, None)
                .unwrap(),
            None
        );
        assert_eq!(last(&s.host).0, "window.op");
    }

    #[test]
    fn a_rejected_tab_command_reaches_its_caller() {
        let s = setup(true);
        answer(&s.host, "tab.op setZoom", json!({ "error": "unsupported" }));
        assert!(matches!(
            s.engine
                .tab_command(s.tab, TabCommand::SetZoom { factor: 1.5 }),
            Err(EngineError::Unsupported(_))
        ));
    }

    #[test]
    fn profile_folders_map_to_desktop_names() {
        let s = setup(true);
        let default = s.engine.default_profile().unwrap();
        assert_eq!(s.engine.load_profile("Default").block().unwrap(), default);
        let named = s.engine.load_profile("Profile p-1").block().unwrap();
        assert_eq!(s.engine.shared.state.lock().profile(named).unwrap(), "p-1");
        answer(
            &s.host,
            "profile.op info",
            json!({ "error": "unsupported" }),
        );
        assert_eq!(s.engine.profile_info(default).unwrap().path, "Default");
        assert_eq!(s.engine.profile_info(named).unwrap().path, "Profile p-1");
    }

    #[test]
    fn services_get_the_profile_name_the_tabs_use() {
        let s = setup(true);
        for (folder, wire) in [
            ("Default", ""),
            ("Profile p-1", "p-1"),
            ("C:\\Users\\me\\Chromium\\Default", ""),
            ("@Work", "@Work"),
            ("", ""),
        ] {
            let _ = s
                .engine
                .call_service("ac_downloads_list", folder, "{}")
                .block();
            assert_eq!(last(&s.host).1["profile"], wire, "{folder}");
        }
    }

    #[test]
    fn stopping_detaches_every_attached_window() {
        let s = setup(true);
        s.engine.stop();
        assert_eq!(*s.host.detached.lock(), vec![WINDOW]);
    }

    #[test]
    fn a_stopped_engine_never_reaches_the_host() {
        let s = setup(true);
        s.engine.stop();
        s.host.calls.lock().clear();
        let _ = s.engine.quit();
        assert!(s.engine.query(EngineQuery::PictureInPictureCloses).is_err());
        assert!(s.host.calls.lock().is_empty());
    }

    #[test]
    fn an_edited_password_goes_through_the_secret_service() {
        let s = setup(true);
        s.engine
            .resolve_password_prompt(
                s.tab,
                PasswordPromptAction::Save,
                Some("me"),
                Some("hunter2"),
            )
            .unwrap();
        let (name, args, _) = last(&s.host);
        assert_eq!(name, "ac_tab_resolve_password");
        assert_eq!(args["profile"], "Work");
        assert!(
            !s.host
                .calls
                .lock()
                .iter()
                .any(|(_, args, _)| args.to_string().contains("hunter2")),
            "the password never travels as a host verb"
        );
    }
}
