use std::time::Duration;

use serde_json::{Value, json};

use super::devtools::{forget_inspection, inspect_owner, inspection_events, watch_inspection};
use super::issues::{MAX_ISSUES, describe_issues};
use super::kit::{bad, failed, or_done, refused};
use super::source_maps::{MAX_MAPS_PER_CALL, Resolver};
use super::stacks::{CAUSE_CHAIN_FUNCTION, chain_of, resolve_chain};
use super::tab_engine::{engine_failure, engine_tab};
use super::table::{Done, SocketMethod, method};
use super::targets::{Serving, tab_of, timer};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn count(field: &'static str, by: usize) {
    if by > 0 {
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(consent.as_ref(), field, by as u64);
    }
}

pub fn stack_trace(params: &Value) -> Result<Value, ControlError> {
    let chain = chain_of(params.get("error").unwrap_or(&Value::Null));
    if chain.is_empty() {
        return Err(bad(
            "error must be an error ({name, message, stack, cause}), a list of them, or {exceptionDetails}.",
        ));
    }
    let mut resolver = Resolver::new(
        params.get("sourceMaps").and_then(Value::as_object),
        params.get("scripts").and_then(Value::as_object),
    );
    let resolved = resolve_chain(&chain, &mut resolver);
    count(
        "cli_devtools_source_maps_resolved",
        resolver.resolved_count(),
    );
    count("cli_devtools_source_maps_failed", resolver.failures.len());
    Ok(json!({
        "chain": resolved,
        "sourceMaps": { "resolved": resolver.resolved_count(), "failed": resolver.failures_json() },
    }))
}

pub const SESSION_ENDED: &str = "The inspection session ended before it finished.";
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

pub const INSPECTION_METHODS: &[&str] = &[
    "Tracing.start",
    "Tracing.end",
    "Audits.enable",
    "Audits.disable",
    "DOM.enable",
    "DOM.disable",
    "DOM.getDocument",
    "DOM.querySelector",
    "CSS.enable",
    "CSS.disable",
    "CSS.getMatchedStylesForNode",
    "CSS.getComputedStyleForNode",
    "Debugger.enable",
    "Debugger.disable",
    "Debugger.setBreakpoint",
    "Debugger.setBreakpointByUrl",
    "Debugger.removeBreakpoint",
    "Page.reload",
];

fn disable_of(method: &str) -> Option<&'static str> {
    Some(match method {
        "Audits.enable" => "Audits.disable",
        "DOM.enable" => "DOM.disable",
        "CSS.enable" => "CSS.disable",
        "Debugger.enable" => "Debugger.disable",
        _ => return None,
    })
}

pub struct Inspection {
    engine: std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    profile: String,
    owner: String,
    session: i64,
    enabled: parking_lot::Mutex<Vec<&'static str>>,
}

impl Inspection {
    pub async fn open(c: &AppCoordinator, tab: &ardia_state::TabId) -> Result<Self, ControlError> {
        let (Some(engine), Some(target)) = (c.engine(), engine_tab(c, tab)) else {
            return Err(failed(
                "This Ardia can't open a DevTools inspection session on a tab yet.",
            ));
        };
        let owner = inspect_owner();
        let losses_seen = super::devtools::losses();
        let open = json!({ "tab": target.chrome_tab, "owner": owner, "scope": "inspect" });
        let opening =
            engine.call_service("ac_cli_devtools_open", &target.profile, &open.to_string());
        let opened =
            futures::future::select(Box::pin(opening), Box::pin(timer(OPEN_TIMEOUT))).await;
        let opened = match opened {
            futures::future::Either::Left((answer, _)) => answer.map_err(engine_failure)?,
            futures::future::Either::Right(_) => {
                return Err(failed("The tab didn't open an inspection session in time."));
            }
        };
        let session = opened.get("session").and_then(Value::as_i64).unwrap_or(0);
        if !super::devtools::opened_alive(
            engine.as_ref(),
            session,
            &owner,
            &target.profile,
            losses_seen,
        )
        .await
        {
            return Err(failed("The tab's inspection session ended as it opened."));
        }
        watch_inspection(session, &target.profile, &owner);
        Ok(Self {
            engine,
            profile: target.profile,
            owner,
            session,
            enabled: parking_lot::Mutex::new(Vec::new()),
        })
    }

    pub async fn send(&self, method: &str, params: Value) -> Result<Value, ControlError> {
        let Some(&known) = INSPECTION_METHODS.iter().find(|m| **m == method) else {
            return Err(refused(format!(
                "An inspection session never sends {method}."
            )));
        };
        let args = json!({ "session": self.session, "owner": self.owner, "method": known, "params": params });
        let reply = self
            .engine
            .call_service("ac_cli_devtools_send", &self.profile, &args.to_string())
            .await
            .map_err(engine_failure)?;
        if disable_of(known).is_some() && !self.enabled.lock().contains(&known) {
            self.enabled.lock().push(known);
        }
        inspection_reply(&reply)
    }

    pub fn events(&self) -> Result<Vec<(String, Value)>, ControlError> {
        inspection_events(self.session).ok_or_else(|| failed(SESSION_ENDED))
    }

    pub fn session(&self) -> i64 {
        self.session
    }

    pub fn is_closed(&self) -> bool {
        !super::devtools::inspection_open(self.session)
    }

    pub fn close(&self) {
        if self.is_closed() {
            return;
        }
        forget_inspection(self.session);
        for enable in self.enabled.lock().iter().rev() {
            if let Some(disable) = disable_of(enable) {
                let args = json!({ "session": self.session, "owner": self.owner, "method": disable, "params": {} });
                drop(self.engine.call_service(
                    "ac_cli_devtools_send",
                    &self.profile,
                    &args.to_string(),
                ));
            }
        }
        let close = json!({ "session": self.session, "owner": self.owner });
        drop(
            self.engine
                .call_service("ac_cli_devtools_close", &self.profile, &close.to_string()),
        );
    }
}

fn issues(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    if params.get("tab").is_some() && params.get("issues").is_some() {
        return done(Err(bad("Give tab or issues, not both.")));
    }
    let Some(tab_param) = params.get("tab") else {
        let Some(list) = params.get("issues").and_then(Value::as_array) else {
            return done(Err(bad(
                "Give a tab to collect its issues, or issues to explain.",
            )));
        };
        let mut described = describe_issues(list);
        count(
            "cli_devtools_issues_reported",
            described["issues"].as_array().map_or(0, Vec::len),
        );
        described["tab"] = Value::Null;
        return done(Ok(described));
    };
    let state = c.store().snapshot();
    let tab = or_done!(tab_of(&state, Some(tab_param)), done);
    let wait = Duration::from_millis(params.get("waitMs").and_then(Value::as_u64).unwrap_or(500));
    let serving = Serving::new(c, connection, "devtools.issues");
    let weak = c.weak();
    c.spawn(async move {
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(failed(SESSION_ENDED)));
        };
        let inspection = or_done!(Inspection::open(&coordinator, &tab).await, done);
        drop(coordinator);
        let outcome = match inspection.send("Audits.enable", json!({})).await {
            Err(problem) => Err(problem),
            Ok(_) => {
                let _ = timer(wait).await;
                inspection.events()
            }
        };
        inspection.close();
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        let events = or_done!(outcome, done);
        let raw: Vec<Value> = events
            .into_iter()
            .filter(|(method, _)| method == "Audits.issueAdded")
            .map(|(_, params)| params)
            .take(MAX_ISSUES * 4)
            .collect();
        let mut described = describe_issues(&raw);
        count(
            "cli_devtools_issues_reported",
            described["issues"].as_array().map_or(0, Vec::len),
        );
        described["tab"] = json!(tab.as_str());
        done(Ok(described))
    });
}

async fn styles_in(
    inspection: &Inspection,
    selector: &str,
    properties: Option<Vec<String>>,
) -> Result<Value, ControlError> {
    inspection.send("DOM.enable", json!({})).await?;
    inspection.send("CSS.enable", json!({})).await?;
    let doc = inspection
        .send("DOM.getDocument", json!({ "depth": 0 }))
        .await?;
    let Some(root) = super::source_maps::safe_whole(doc.get("root").and_then(|r| r.get("nodeId")))
    else {
        return Err(failed("The page has no document to inspect."));
    };
    let shown = super::source_maps::utf16_slice(selector, 120);
    let found = inspection
        .send(
            "DOM.querySelector",
            json!({ "nodeId": root, "selector": selector }),
        )
        .await
        .map_err(|_| bad(format!("{shown} isn't a valid CSS selector.")))?;
    let node = super::source_maps::safe_whole(found.get("nodeId")).filter(|n| *n > 0);
    let Some(node) = node else {
        return Err(failed(format!("Nothing on the page matches {shown}.")));
    };
    let matched = inspection
        .send("CSS.getMatchedStylesForNode", json!({ "nodeId": node }))
        .await?;
    let computed = inspection
        .send("CSS.getComputedStyleForNode", json!({ "nodeId": node }))
        .await?;
    let mut headers = std::collections::HashMap::new();
    for (method, params) in inspection.events()? {
        if method == "CSS.styleSheetAdded"
            && headers.len() < 5000
            && let Some((id, header)) = super::cascade::header_of(&params)
        {
            headers.insert(id, header);
        }
    }
    let wanted = properties
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| super::cascade::declared_properties(&matched));
    Ok(json!({
        "selector": selector,
        "properties": super::cascade::cascade_for(&matched, &computed, &wanted, &headers),
    }))
}

fn styles(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    let selector = params
        .get("selector")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if selector.trim().is_empty()
        || selector.encode_utf16().count() > super::cascade::SELECTOR_LIMIT
        || selector.contains('\0')
    {
        return done(Err(bad(format!(
            "selector must be a CSS selector of at most {} characters.",
            super::cascade::SELECTOR_LIMIT
        ))));
    }
    let properties: Option<Vec<String>> =
        params
            .get("properties")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
    let serving = Serving::new(c, connection, "devtools.styles");
    let weak = c.weak();
    c.spawn(async move {
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(failed(SESSION_ENDED)));
        };
        let inspection = or_done!(Inspection::open(&coordinator, &tab).await, done);
        drop(coordinator);
        let outcome = styles_in(&inspection, &selector, properties).await;
        inspection.close();
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        match outcome {
            Ok(mut result) => {
                count("cli_devtools_style_lookups", 1);
                result["tab"] = json!(tab.as_str());
                done(Ok(result))
            }
            Err(problem) => done(Err(problem)),
        }
    });
}

fn stack_trace_method(_: &AppCoordinator, _: u64, params: &Value) -> Result<Value, ControlError> {
    stack_trace(params)
}

fn cause_chain(_: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(json!({ "functionDeclaration": CAUSE_CHAIN_FUNCTION }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "devtools.issues", false, Later(issues) wait Some(Duration::from_secs(30)), "{tab, issues:[{code, kind, severity, title, explanation, fix, reasons, affected:{request, nodeId, frameId, source, cookie}}], dropped, byKind}",
        "DevTools Issues for a tab (CORS, cookies and SameSite, Content Security Policy, mixed content, deprecations, …), each explained with a fix and the affected request, element, source line or cookie (never its value). Or explain Audits.issueAdded payloads you pass as issues",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "waitMs": { "type": "integer", "description": "How long to listen for new issues after the existing ones arrive, in milliseconds (default 500)", "minimum": 0, "maximum": 10000 },
            "issues": { "type": "array", "maxItems": MAX_ISSUES * 4, "description": "Audits.issueAdded payloads (or their issue objects) to explain instead of reading a tab" }
        }, "required": [], "additionalProperties": false })
    },
    method! {
        "devtools.styles", false, Later(styles) wait Some(Duration::from_secs(60)), "{tab, selector, properties:[{property, computed, winner:{value, important, origin, selector, specificity, source, inheritedFrom}, overridden:[{…, reason}]}]}",
        "Which CSS rule wins for each property of the first element matching a selector: the winning declaration with its selector, specificity, origin and stylesheet line, every overridden one with why it lost, and the computed value. Without properties, the ones the page's own rules set",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "selector": { "type": "string", "description": "A CSS selector; the first match is inspected" },
            "properties": { "type": "array", "items": { "type": "string", "pattern": "^(?:--[A-Za-z0-9_-]{1,200}|-?[a-zA-Z][a-zA-Z0-9-]{0,80})$" }, "maxItems": super::cascade::MAX_PROPERTIES, "description": "CSS property names to explain" }
        }, "required": ["tab", "selector"], "additionalProperties": false })
    },
    method! {
        "devtools.stackTrace", false, Now(stack_trace_method), "{chain:[{name, message, frames:[{functionName, url, line, column, async, original:{source, line, column, name}}]}], sourceMaps:{resolved, failed:[{url, reason}]}}",
        "Resolve an error's stack through source maps, keeping its whole Error.cause chain. error is {name, message, stack, cause}, a list of those (what Runtime.callFunctionOn on the error with devtools.causeChainFunction returns), or {exceptionDetails}. Maps come only from what you pass: sourceMaps (a map, its JSON, or a data: URL) or scripts (a script's text, whose inline data: map is read). Ardia fetches nothing",
        json!({ "type": "object", "properties": {
            "error": { "type": ["object", "array"], "description": "The error, its cause chain, or {exceptionDetails, causes}" },
            "sourceMaps": { "type": "object", "description": format!("Source maps by script address (a map, its JSON or a data: URL), at most {MAX_MAPS_PER_CALL}") },
            "scripts": { "type": "object", "description": format!("Script text by script address, for scripts with an inline data: source map, at most {MAX_MAPS_PER_CALL}") }
        }, "required": ["error"], "additionalProperties": false })
    },
    method! {
        "devtools.causeChainFunction", false, Now(cause_chain), "{functionDeclaration}",
        "A function declaration to pass to Runtime.callFunctionOn with an error as this: it answers the error and its Error.cause chain as [{name, message, stack}] for devtools.stackTrace",
        json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
    },
];

fn inspection_reply(reply: &Value) -> Result<Value, ControlError> {
    if let Some(message) = super::devtools::size_refusal(reply) {
        return Err(failed(message));
    }
    Ok(reply.get("result").cloned().unwrap_or(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_inspection_reply_returns_an_error_instead_of_empty_result() {
        let refused = json!({
            "refused": "reply_too_large",
            "message": "The reply is over the cap."
        });
        let problem = inspection_reply(&refused).expect_err("oversized reply must fail");
        assert_eq!(problem.code, "failed");
        assert_eq!(problem.message, "The reply is over the cap.");
        assert_eq!(
            inspection_reply(&json!({ "result": { "matched": 1 } })).expect("normal reply"),
            json!({ "matched": 1 })
        );
    }

    #[test]
    fn stack_traces_match_the_old_apps_resolver() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/stack_traces.json"))
            .expect("fixture parses");
        assert!(cases.len() >= 10);
        let mut wrong = Vec::new();
        for case in &cases {
            let got = stack_trace(&case["params"]).map_err(|e| e.message);
            let want = match case.get("error") {
                Some(message) => Err(message.as_str().unwrap_or_default().to_owned()),
                None => Ok(case["result"].clone()),
            };
            if got != want {
                wrong.push(format!("{}\n got  {got:?}\n want {want:?}", case["params"]));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
