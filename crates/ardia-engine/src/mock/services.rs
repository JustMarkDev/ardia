use super::{MockBrowserEngine, MockCall};
use crate::error::{EngineError, EngineResult};
use crate::services::{ServiceArgs, ServiceName, parse_service_reply, wipe_value};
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
            None => Err(EngineError::MissingService(name.as_str().to_owned())),
        };
        if secret {
            wipe_value(&mut parsed);
        }
        answer
    }
}
