use super::{MockBrowserEngine, MockCall};
use crate::error::{EngineError, EngineResult};
use crate::services::{ServiceArgs, ServiceName, parse_service_reply, wipe_value};
use crate::types::EngineTabId;
use serde_json::{Value, json};

impl MockBrowserEngine {
    pub(super) fn run_service(
        &self,
        name: &str,
        profile_dir: &str,
        args_json: &str,
        secret: bool,
    ) -> EngineResult<Value> {
        let name = ServiceName::new(name)?;
        if !name.is_registered() {
            return Err(EngineError::MissingService(name.as_str().to_owned()));
        }
        if name.is_secret() && !secret {
            return Err(EngineError::bad_argument(format!(
                "{} carries secrets: use call_service_secret",
                name.as_str()
            )));
        }
        let args = ServiceArgs::json(args_json)?;
        let mut parsed: Value = serde_json::from_str(args.as_str())
            .map_err(|error| EngineError::bad_argument(error.to_string()))?;
        self.record(MockCall::Service {
            name: name.as_str().to_owned(),
            profile_dir: profile_dir.to_owned(),
            args: if secret {
                json!("<secret>")
            } else {
                parsed.clone()
            },
        });
        let handler = self.services.read().get(name.as_str()).cloned();
        let answer = match handler {
            Some(handler) => handler(profile_dir, &parsed)
                .and_then(|value| parse_service_reply(name.as_str(), Some(&value.to_string()))),
            None if name.as_str() == "ac_profile_data_delete" => self.delete_profile_data(&parsed),
            None => Err(EngineError::MissingService(name.as_str().to_owned())),
        };
        if secret {
            wipe_value(&mut parsed);
        }
        answer
    }

    fn delete_profile_data(&self, args: &Value) -> EngineResult<Value> {
        let mut events = Vec::new();
        {
            let mut state = self.state.lock();
            let found = state
                .profiles
                .iter()
                .find(|(_, p)| {
                    args["folder"] == *p.info.name && !p.info.off_the_record && !p.info.destroyed
                })
                .map(|(id, _)| *id);
            if found.is_none() || found == state.default_profile {
                return Err(EngineError::bad_argument(
                    "this profile's data can't be deleted",
                ));
            }
            let tabs: Vec<EngineTabId> = state
                .tabs
                .iter()
                .filter(|(_, t)| !t.info.closed && t.info.profile == found)
                .map(|(id, _)| *id)
                .collect();
            for tab in tabs {
                state.remove_tab(tab, &mut events);
            }
            if let Some(entry) = found.and_then(|id| state.profiles.get_mut(&id)) {
                entry.info.destroyed = true;
            }
        }
        self.publish_all(events);
        Ok(json!({ "deleted": true }))
    }
}
