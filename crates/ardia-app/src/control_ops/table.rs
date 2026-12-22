use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{Value, json};

use super::kit::{bad, failed};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const A_PERSON_ANSWERS: Duration = Duration::from_secs(110);

pub type Done = Box<dyn FnOnce(Result<Value, ControlError>) + Send + 'static>;

pub type RunNow = fn(&AppCoordinator, u64, &Value) -> Result<Value, ControlError>;

pub type RunLater = fn(&AppCoordinator, u64, Value, Done);

pub enum Run {
    Now(RunNow),
    Later(RunLater),
}

pub struct SocketMethod {
    pub name: &'static str,
    pub mutates: bool,
    pub description: &'static str,
    pub params: fn() -> Value,
    pub result: &'static str,
    pub run: Run,
    pub wait: Option<Duration>,
}

macro_rules! method {
    (@wait) => { None };
    (@wait $wait:expr) => { $wait };
    ($name:literal, $mutates:literal, $run:ident($f:path) $(wait $wait:expr)?, $result:expr, $description:expr, $params:expr $(,)?) => {
        $crate::control_ops::table::SocketMethod {
            name: $name,
            mutates: $mutates,
            description: $description,
            params: || $params,
            result: $result,
            run: $crate::control_ops::table::Run::$run($f),
            wait: $crate::control_ops::table::method!(@wait $($wait)?),
        }
    };
}

pub(crate) use method;

impl SocketMethod {
    pub fn area(&self) -> &'static str {
        self.name.split('.').next().unwrap_or(self.name)
    }

    pub fn catalog_row(&self) -> Value {
        json!({
            "name": self.name,
            "area": self.area(),
            "mutates": self.mutates,
            "description": self.description,
            "params": (self.params)(),
            "result": self.result,
        })
    }

    pub fn checked(&self, params: &Value) -> Result<(), ControlError> {
        static EMPTY_OBJECT: LazyLock<Value> = LazyLock::new(|| json!({}));
        let params = if params.is_null() {
            &*EMPTY_OBJECT
        } else {
            params
        };
        let schema = cached_schema(self);
        match super::schema::schema_problem(schema, params, "params") {
            Some(problem) => Err(bad(format!("{}: {problem}", self.name))),
            None => Ok(()),
        }
    }
}

const AREAS: &[&[SocketMethod]] = &[
    super::splits::METHODS,
    super::peek::METHODS,
    super::settings::METHODS,
    super::bookmarks::METHODS,
    super::downloads::METHODS,
    super::history::METHODS,
    super::profiles::METHODS,
    super::pins::METHODS,
    super::sites::METHODS,
    super::extensions::METHODS,
    super::presets::METHODS,
    super::media::METHODS,
    super::secrets::METHODS,
    super::sync::METHODS,
    super::live::METHODS,
    super::menus::METHODS,
    super::windows::METHODS,
    super::tab_engine::METHODS,
    super::tab_fork::METHODS,
    super::interceptors::METHODS,
    super::devtools::METHODS,
    super::prompts::METHODS,
    super::devtools_inspect::METHODS,
    super::logpoints::METHODS,
    super::perf::METHODS,
    super::offscreen::METHODS,
    super::spaces::METHODS,
    super::shared_folders::METHODS,
    super::favicons::METHODS,
    super::air_traffic::METHODS,
    super::files::METHODS,
    super::focus::METHODS,
    super::handoff::METHODS,
    super::remote::METHODS,
    super::challenge::METHODS,
    super::page_window_drag::METHODS,
    super::features::METHODS,
    super::dev::METHODS,
    super::debug::METHODS,
];

pub fn methods() -> impl Iterator<Item = &'static SocketMethod> {
    AREAS.iter().flat_map(|area| area.iter())
}

pub fn connection_closed(connection: u64) {
    super::history::drop_handles(connection);
}

pub fn listed() -> impl Iterator<Item = &'static SocketMethod> {
    methods().filter(|m| !super::menus::UNLISTED.contains(&m.name))
}

static BY_NAME: LazyLock<HashMap<&'static str, &'static SocketMethod>> =
    LazyLock::new(|| methods().map(|m| (m.name, m)).collect());

static SCHEMAS: LazyLock<HashMap<&'static str, Value>> =
    LazyLock::new(|| methods().map(|m| (m.name, (m.params)())).collect());

fn cached_schema(method: &SocketMethod) -> &'static Value {
    SCHEMAS
        .get(method.name)
        .expect("every SocketMethod in table has a cached schema")
}

pub fn find(name: &str) -> Option<&'static SocketMethod> {
    BY_NAME.get(name).copied()
}

pub fn answer_now(
    coordinator: &AppCoordinator,
    connection: u64,
    method: &SocketMethod,
    params: &Value,
) -> Result<Value, ControlError> {
    method.checked(params)?;
    match method.run {
        Run::Now(run) => run(coordinator, connection, params),
        Run::Later(_) => Err(failed(format!(
            "{} answers later, and this path answers only at once.",
            method.name
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_and_unlisted_methods_match_the_wire_contract() {
        use sha2::{Digest, Sha256};

        let listed = crate::control_protocol::catalog();
        let unlisted: Vec<_> = methods()
            .filter(|method| super::super::menus::UNLISTED.contains(&method.name))
            .map(SocketMethod::catalog_row)
            .collect();
        let mut catalog = json!({ "listed": listed, "unlisted": unlisted });
        catalog.sort_all_objects();
        assert_eq!(
            format!("{:x}", Sha256::digest(catalog.to_string())),
            "4cac88f4df47d9371d1990f17ac1e7fd9996a6e2370330290837e354ccbc1c1c",
            "review changes to the ordered socket catalog and its schemas before updating the digest"
        );
    }

    #[test]
    fn every_method_that_asks_the_user_waits_long_enough_for_a_person_to_answer() {
        let asking: Vec<&SocketMethod> = methods()
            .filter(|m| m.description.contains("Ardia asks"))
            .collect();
        assert!(
            asking.len() >= 4,
            "only {} asking methods found",
            asking.len()
        );
        for method in asking {
            assert!(
                method.wait.is_some_and(|wait| wait >= A_PERSON_ANSWERS),
                "{} asks the user but answers within {:?}",
                method.name,
                method.wait
            );
        }
    }

    #[test]
    fn every_table_method_is_named_once_and_off_the_fixed_catalog() {
        let mut seen = std::collections::HashSet::new();
        for method in methods() {
            assert!(
                seen.insert(method.name),
                "{} is in the table twice",
                method.name
            );
            assert!(
                !crate::control_protocol::CATALOG
                    .iter()
                    .any(|spec| spec.name == method.name),
                "{} is in the table and in CATALOG",
                method.name
            );
            assert!(
                (method.params)().is_object(),
                "{} has no params schema",
                method.name
            );
        }
    }

    fn whole_decimal_counts(run: impl FnOnce()) -> (u64, u64) {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        run();
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let field = |name: &str| counts.get(name).and_then(Value::as_u64).unwrap_or(0);
        (
            field("cli_whole_decimals"),
            field("cli_whole_decimals_unconverted"),
        )
    }

    fn send() -> &'static SocketMethod {
        find("devtools.send").expect("devtools.send")
    }

    #[test]
    fn a_whole_decimal_parse_request_converted_is_never_counted_as_unconverted() {
        let counts = whole_decimal_counts(|| {
            let request = crate::control_protocol::parse_request(
                br#"{"id":1,"method":"devtools.send","params":{"session":3.0,"method":"Page.reload"}}"#,
            )
            .expect("parsed");
            assert_eq!(request.params["session"].as_i64(), Some(3));
            assert!(send().checked(&request.params).is_ok());
        });
        assert_eq!(counts, (1, 0));
    }

    #[test]
    fn a_whole_decimal_that_skips_parse_request_is_counted_when_its_check_accepts_it() {
        for session in ["3.0", "1e0", "30e-1"] {
            let params: Value = serde_json::from_str(&format!(
                r#"{{"session":{session},"method":"Page.reload"}}"#
            ))
            .expect("json");
            let counts = whole_decimal_counts(|| {
                assert!(send().checked(&params).is_ok(), "{session}");
                assert!(send().checked(&params).is_ok(), "{session}");
            });
            assert_eq!(counts, (0, 2), "{session}");
        }
    }

    #[test]
    fn integers_fractions_and_refused_requests_are_never_counted_as_unconverted() {
        let counts = whole_decimal_counts(|| {
            assert!(
                send()
                    .checked(&json!({ "session": 3, "method": "Page.reload" }))
                    .is_ok()
            );
            assert!(
                send()
                    .checked(&json!({ "session": 3.5, "method": "Page.reload" }))
                    .is_err()
            );
            assert!(
                send()
                    .checked(&json!({ "session": 0.0, "method": "Page.reload" }))
                    .is_err()
            );
            assert!(
                send()
                    .checked(&json!({ "session": 3.0, "method": 4 }))
                    .is_err()
            );
            assert!(
                send()
                    .checked(
                        &json!({ "session": 3, "method": "Page.reload", "params": { "x": 1.0 } })
                    )
                    .is_ok()
            );
        });
        assert_eq!(counts, (0, 0));
    }
}
