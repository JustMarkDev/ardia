use super::*;

impl DesktopShared {
    pub(super) fn answer(&self, question: &Value) -> Option<Value> {
        let Value::Object(question) = question else {
            return None;
        };
        match question.get("question").and_then(Value::as_str) {
            Some("holdsTerminate") => return None,
            Some("dialogParent") => return self.dialog_parent(question.get("window")),
            _ => {}
        }
        let mut question = question.clone();
        {
            let state = self.state.try_lock()?;
            let tab = match question.remove("tab") {
                None | Some(Value::Null) => None,
                Some(key) => Some(*state.keys.get(key.as_str()?)?),
            };
            let window = match question.remove("window") {
                None | Some(Value::Null) => None,
                Some(handle) => {
                    let native = handle.as_str()?.parse::<u64>().ok()?;
                    let (id, _) = state
                        .windows
                        .iter()
                        .find(|(_, window)| window.native == native)?;
                    Some(*id)
                }
            };
            if let Some(tab) = tab {
                question.insert("tab".into(), json!(tab.get()));
            }
            if let Some(window) = window {
                question.insert("window".into(), json!(window.get()));
            }
        }
        let policy = self.policy.read().clone();
        crate::policy::answer(
            &*policy,
            &|| self.bus.has_subscribers(),
            &Value::Object(question),
        )
    }

    fn dialog_parent(&self, asked_from: Option<&Value>) -> Option<Value> {
        let window = match asked_from {
            Some(window) => window.as_str()?.parse::<u64>().ok()?,
            None => {
                let policy = self.policy.read().clone();
                policy.dialog_parent()?
            }
        };
        let toplevel =
            resolve_wayland_shell(window).map(|shell| (shell.toplevel as usize as u64).to_string());
        Some(json!({ "window": window.to_string(), "toplevel": toplevel }))
    }
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn app_window_closed_now(&self, native: u64) {
        if self.on_owner().is_err() || self.transport.backend() != EngineBackend::Linux {
            return;
        }
        let hosts_pages = self
            .shared
            .state
            .lock()
            .windows
            .values()
            .any(|window| window.attached && window.native == native);
        if !hosts_pages {
            self.transport.detach_surface(native);
        }
    }
}
