use super::{
    DesktopEngine, DesktopShared, DesktopState, DesktopTransport, EngineEvent, EngineProfileId,
    EngineResult, EngineTabId, EngineWindowId, ExtensionWindowRequest, ExtensionWindowState, Value,
    WindowCommand, json,
};

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn extension_window_command(
        &self,
        window: EngineWindowId,
        command: WindowCommand,
    ) -> EngineResult<()> {
        self.shared.state.lock().window(window)?;
        if !self.host_presents_extension_windows() {
            return Ok(());
        }
        let WindowCommand::ExtensionWindow {
            tabs,
            focused,
            state: look,
            done,
            active,
            pinned,
        } = command
        else {
            return self.window_op_command(window, command);
        };
        let (keys, active_key, pinned_keys): (Vec<String>, Option<String>, usize) = {
            let state = self.shared.state.lock();
            let key_of = |tab: &EngineTabId| state.tabs.get(tab).map(|entry| entry.key.clone());
            (
                tabs.iter().filter_map(key_of).collect(),
                active.as_ref().and_then(key_of),
                tabs.iter().take(pinned).filter_map(key_of).count(),
            )
        };
        let mut payload = json!({ "op": "extensionWindow", "tabs": keys, "focused": focused, "state": look, "active": active_key });
        if !done.is_empty() {
            payload["done"] = json!(done);
        }
        if pinned_keys > 0 {
            payload["pinned"] = json!(pinned_keys);
        }
        self.window_op_payload(window, payload)
    }
}

impl DesktopState {
    fn tabs_named(&self, keys: Option<&Value>) -> Result<Vec<EngineTabId>, &'static str> {
        let Some(keys) = keys else {
            return Ok(Vec::new());
        };
        keys.as_array()
            .ok_or("the tabs aren't a list")?
            .iter()
            .map(|key| {
                key.as_str()
                    .and_then(|key| self.keys.get(key).copied())
                    .ok_or("no such tab")
            })
            .collect()
    }
}

impl DesktopShared {
    pub(super) fn deliver_extension_request(&self, topic: &str, json: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(json) else {
            return self.reject("an extension window request that isn't JSON");
        };
        let request = payload
            .get("request")
            .and_then(Value::as_str)
            .filter(|request| !request.is_empty())
            .map(str::to_owned);
        let Some(request) = request else {
            return self.reject("an extension window request without an id");
        };
        let resolved = {
            let state = self.state.lock();
            resolve_extension_request(&state, topic, request.clone(), &payload)
        };
        let event = resolved.unwrap_or_else(|error| ExtensionWindowRequest::Unresolvable {
            request,
            error: error.to_owned(),
        });
        self.bus.publish(EngineEvent::ExtensionWindowRequest(event));
    }
}

fn requested_state(value: Option<&Value>) -> Result<Option<ExtensionWindowState>, &'static str> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(state) => serde_json::from_value(state.clone())
            .map(Some)
            .map_err(|_| "that window state isn't one Ardia knows"),
    }
}

fn resolve_extension_request(
    state: &DesktopState,
    topic: &str,
    request: String,
    payload: &Value,
) -> Result<ExtensionWindowRequest, &'static str> {
    let window = || {
        payload
            .get("window")
            .and_then(|handle| state.window_with_handle(handle))
            .ok_or("no such window")
    };
    let flag = |field: &str| payload.get(field).and_then(Value::as_bool);
    Ok(match topic {
        "extensionMoveTabs" => {
            let tabs = state.tabs_named(payload.get("tabs"))?;
            if tabs.is_empty() {
                return Err("no tabs to move");
            }
            let before = match payload.get("before") {
                None | Some(Value::Null) => None,
                Some(key) => Some(
                    key.as_str()
                        .and_then(|key| state.keys.get(key).copied())
                        .ok_or("no such tab")?,
                ),
            };
            ExtensionWindowRequest::MoveTabs {
                request,
                tabs,
                window: window()?,
                before,
            }
        }
        "extensionCreateWindow" => {
            let urls = match payload.get("urls") {
                None | Some(Value::Null) => Vec::new(),
                Some(urls) => urls
                    .as_array()
                    .ok_or("the urls aren't a list")?
                    .iter()
                    .map(|url| url.as_str().map(str::to_owned).ok_or("a url isn't text"))
                    .collect::<Result<_, _>>()?,
            };
            let (profile, incognito) = profile_for_new_window(state, payload)?;
            ExtensionWindowRequest::CreateWindow {
                request,
                tabs: state.tabs_named(payload.get("tabs"))?,
                urls,
                focused: flag("focused").unwrap_or(true),
                state: requested_state(payload.get("state"))?.unwrap_or_default(),
                popup: payload.get("type").and_then(Value::as_str) == Some("popup"),
                profile,
                incognito,
            }
        }
        "extensionUpdateWindow" => ExtensionWindowRequest::UpdateWindow {
            request,
            window: window()?,
            focused: flag("focused"),
            state: requested_state(payload.get("state"))?,
        },
        _ => ExtensionWindowRequest::RemoveWindow {
            request,
            window: window()?,
            profile: profile_named(state, payload)?,
        },
    })
}

fn profile_for_new_window(
    state: &DesktopState,
    payload: &Value,
) -> Result<(Option<EngineProfileId>, bool), &'static str> {
    let incognito = payload
        .get("incognito")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let unissued_private_original = || {
        payload
            .get("profile")
            .and_then(Value::as_str)
            .and_then(|name| name.strip_prefix('@'))
            .and_then(|original| state.profile_id(original))
    };
    match profile_named(state, payload) {
        Ok(profile) => Ok((profile, incognito)),
        Err(problem) => unissued_private_original()
            .map(|original| (Some(original), true))
            .ok_or(problem),
    }
}

fn profile_named(
    state: &DesktopState,
    payload: &Value,
) -> Result<Option<EngineProfileId>, &'static str> {
    match payload.get("profile").and_then(Value::as_str) {
        None => Ok(None),
        Some(name) => state.profile_id(name).map(Some).ok_or("no such profile"),
    }
}
