use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use super::source_maps::text;

pub const MAX_ISSUES: usize = 200;
const MAX_TEXT: usize = 2048;

fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value.and_then(Value::as_object).and_then(|f| f.get(key))
}

fn num(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|v| v.as_f64().is_some_and(f64::is_finite))
        .cloned()
}

fn words(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| text(Some(v), 128))
                .take(16)
                .collect()
        })
        .unwrap_or_default()
}

fn shown_number(value: &Value) -> String {
    match value.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
        Some(f) => format!("{f}"),
        None => value.to_string(),
    }
}

fn affected_of(details: Option<&Value>) -> Value {
    let request = field(details, "request").filter(|v| v.is_object());
    let location = field(details, "sourceCodeLocation")
        .or_else(|| field(details, "location"))
        .filter(|v| v.is_object());
    let cookie = field(details, "cookie").filter(|v| v.is_object());
    let node = num(field(details, "violatingNodeId"))
        .or_else(|| num(field(details, "nodeId")))
        .or_else(|| num(field(details, "frameOwnerNodeId")));
    let frame = field(details, "frame");
    json!({
        "request": request.map(|r| json!({ "requestId": text(field(Some(r), "requestId"), 256), "url": text(field(Some(r), "url"), MAX_TEXT) })),
        "nodeId": node,
        "frameId": text(field(frame, "frameId"), 256).or_else(|| text(field(details, "frameId"), 256)),
        "source": location.map(|l| json!({ "url": text(field(Some(l), "url"), MAX_TEXT), "line": num(field(Some(l), "lineNumber")), "column": num(field(Some(l), "columnNumber")) })),
        "cookie": cookie.map(|c| json!({ "name": text(field(Some(c), "name"), 256), "domain": text(field(Some(c), "domain"), 256), "path": text(field(Some(c), "path"), 256) })),
        "resourceUrl": text(field(details, "insecureURL"), MAX_TEXT).or_else(|| text(field(details, "blockedURL"), MAX_TEXT)),
    })
}

fn cookie_explained(reason: &str) -> Option<(&'static str, &'static str)> {
    Some(match reason {
        "ExcludeSameSiteUnspecifiedTreatedAsLax" => (
            "The cookie has no SameSite attribute, so it is treated as SameSite=Lax and wasn't sent on this cross-site request.",
            "Set SameSite=None; Secure on cookies meant for cross-site use.",
        ),
        "ExcludeSameSiteNoneInsecure" => (
            "The cookie says SameSite=None without Secure, so the browser refused it.",
            "Add the Secure attribute and serve it over HTTPS.",
        ),
        "ExcludeSameSiteLax" => (
            "The cookie is SameSite=Lax and this request is cross-site, so it wasn't sent.",
            "Use SameSite=None; Secure if the cookie must travel cross-site.",
        ),
        "ExcludeSameSiteStrict" => (
            "The cookie is SameSite=Strict and this request is cross-site, so it wasn't sent.",
            "Loosen SameSite only if the cookie must travel cross-site.",
        ),
        "WarnSameSiteUnspecifiedCrossSiteContext" => (
            "The cookie has no SameSite attribute and was used cross-site; it will stop working as defaults tighten.",
            "Set SameSite explicitly.",
        ),
        "ExcludeThirdPartyPhaseout" => (
            "The browser blocks this third-party cookie.",
            "Move to partitioned cookies (CHIPS), the Storage Access API or first-party state.",
        ),
        "WarnThirdPartyPhaseout" => (
            "This third-party cookie will be blocked as third-party cookies are phased out.",
            "Move to partitioned cookies (CHIPS), the Storage Access API or first-party state.",
        ),
        "ExcludeThirdPartyCookieBlockedInFirstPartySet" => (
            "The browser blocked this third-party cookie even within its related website set.",
            "Use the Storage Access API or partitioned cookies.",
        ),
        "ExcludeDomainNonASCII" | "WarnDomainNonASCII" => (
            "The cookie's Domain attribute has non-ASCII characters.",
            "Punycode-encode the domain.",
        ),
        "ExcludeInvalidSameParty" => (
            "The cookie uses an invalid SameParty attribute.",
            "Remove SameParty.",
        ),
        _ => return None,
    })
}

fn cors_explained(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "MissingAllowOriginHeader" => {
            "The response has no Access-Control-Allow-Origin header, so the page can't read it."
        }
        "AllowOriginMismatch" => {
            "The response's Access-Control-Allow-Origin names a different origin than the page's."
        }
        "WildcardOriginNotAllowed" => {
            "The request sends credentials, so Access-Control-Allow-Origin can't be *."
        }
        "MultipleAllowOriginValues" => "Access-Control-Allow-Origin holds more than one value.",
        "PreflightMissingAllowOriginHeader" => {
            "The preflight response has no Access-Control-Allow-Origin header."
        }
        "PreflightInvalidStatus" => "The preflight request didn't get a 2xx answer.",
        "PreflightDisallowedRedirect" => {
            "The preflight request was redirected, which CORS doesn't allow."
        }
        "MethodDisallowedByPreflightResponse" => {
            "The preflight response doesn't list this request's method in Access-Control-Allow-Methods."
        }
        "HeaderDisallowedByPreflightResponse" => {
            "The preflight response doesn't list one of this request's headers in Access-Control-Allow-Headers."
        }
        "InvalidAllowCredentials" => {
            "The request sends credentials but Access-Control-Allow-Credentials isn't true."
        }
        "CorsDisabledScheme" => "CORS requests only work for http and https addresses.",
        "InsecurePrivateNetwork" => {
            "A request from a less private context to a more private network was blocked (Private Network Access)."
        }
        "PreflightMissingAllowPrivateNetwork" => {
            "The private-network preflight response lacks Access-Control-Allow-Private-Network: true."
        }
        "UnexpectedPrivateNetworkAccess" => {
            "The request reached a more private network than its address space allowed."
        }
        "NoCorsRedirectModeNotFollow" => "A no-cors request must follow redirects.",
        "RedirectContainsCredentials" => "The redirect address contains a user name or password.",
        "DisallowedByMode" => "The request's mode doesn't allow this cross-origin load.",
        _ => return None,
    })
}

fn csp_explained(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "kInlineViolation" => {
            "An inline script or style was blocked by the Content Security Policy."
        }
        "kEvalViolation" => {
            "eval or a similar string-to-code call was blocked by the Content Security Policy."
        }
        "kURLViolation" => {
            "A resource from a source the Content Security Policy doesn't allow was blocked."
        }
        "kTrustedTypesSinkViolation" => "A string reached a DOM sink that requires a Trusted Type.",
        "kTrustedTypesPolicyViolation" => {
            "A Trusted Types policy name isn't allowed by the policy."
        }
        "kWasmEvalViolation" => {
            "WebAssembly compilation was blocked because the policy lacks 'wasm-unsafe-eval'."
        }
        _ => return None,
    })
}

struct Described {
    kind: &'static str,
    severity: &'static str,
    title: String,
    explanation: String,
    fix: String,
    reasons: Vec<String>,
}

fn plain(
    kind: &'static str,
    severity: &'static str,
    title: &str,
    explanation: String,
    fix: &str,
    reasons: Vec<String>,
) -> Described {
    Described {
        kind,
        severity,
        title: title.to_owned(),
        explanation,
        fix: fix.to_owned(),
        reasons,
    }
}

fn describe_cookie(details: Option<&Value>) -> Described {
    let excluded = words(field(details, "cookieExclusionReasons"));
    let mut reasons = excluded.clone();
    reasons.extend(words(field(details, "cookieWarningReasons")));
    let known: Vec<(&str, &str)> = reasons.iter().filter_map(|r| cookie_explained(r)).collect();
    let mut fixes: Vec<&str> = Vec::new();
    for (_, fix) in &known {
        if !fixes.contains(fix) {
            fixes.push(fix);
        }
    }
    let explanation = known.iter().map(|k| k.0).collect::<Vec<_>>().join(" ");
    let explanation = if explanation.is_empty() {
        let listed = reasons.join(", ");
        format!(
            "Cookie issue: {}.",
            if listed.is_empty() {
                "unknown reason"
            } else {
                &listed
            }
        )
    } else {
        explanation
    };
    let fix = fixes.join(" ");
    Described {
        kind: "cookie",
        severity: if excluded.is_empty() {
            "warning"
        } else {
            "error"
        },
        title: if excluded.is_empty() {
            "A cookie will stop working"
        } else {
            "A cookie was blocked"
        }
        .into(),
        explanation,
        fix: if fix.is_empty() {
            "Check the cookie's SameSite, Secure, Domain and Partitioned attributes.".into()
        } else {
            fix
        },
        reasons,
    }
}

fn describe(code: &str, details: Option<&Value>) -> Described {
    match code {
        "CookieIssue" => describe_cookie(details),
        "CorsIssue" => {
            let status = field(details, "corsErrorStatus");
            let reason = text(field(status, "corsError"), 128).unwrap_or_else(|| "Unknown".into());
            let parameter = text(field(status, "failedParameter"), 256).filter(|p| !p.is_empty());
            let base = cors_explained(&reason)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("CORS refused the request ({reason})."));
            let explanation = match parameter {
                Some(p) => format!("{base} Failed value: {p}."),
                None => base,
            };
            plain(
                "cors",
                if field(details, "isWarning") == Some(&Value::Bool(true)) {
                    "warning"
                } else {
                    "error"
                },
                "A cross-origin request was blocked",
                explanation,
                "Have the server send matching Access-Control-Allow-* headers for this origin, method and headers, or fetch it from the same origin.",
                vec![reason],
            )
        }
        "ContentSecurityPolicyIssue" => {
            let kind =
                text(field(details, "contentSecurityPolicyViolationType"), 128).unwrap_or_default();
            let directive =
                text(field(details, "violatedDirective"), 256).filter(|d| !d.is_empty());
            let report_only = field(details, "isReportOnly") == Some(&Value::Bool(true));
            let blocked = text(field(details, "blockedURL"), MAX_TEXT).filter(|b| !b.is_empty());
            let mut explanation = csp_explained(&kind)
                .unwrap_or("The Content Security Policy blocked this.")
                .to_owned();
            if let Some(d) = directive {
                explanation.push_str(&format!(" Violated directive: {d}."));
            }
            if let Some(b) = blocked {
                explanation.push_str(&format!(" Blocked: {b}."));
            }
            plain(
                "csp",
                if report_only { "warning" } else { "error" },
                if report_only {
                    "Content Security Policy would block this (report-only)"
                } else {
                    "Content Security Policy blocked this"
                },
                explanation,
                "Move inline code to files, use nonces or hashes, or add the source to the directive if it is trusted.",
                vec![if kind.is_empty() {
                    "unknown".into()
                } else {
                    kind
                }],
            )
        }
        "MixedContentIssue" => {
            let status = text(field(details, "resolutionStatus"), 128).unwrap_or_default();
            let blocked = status == "MixedContentBlocked";
            let insecure = text(field(details, "insecureURL"), MAX_TEXT)
                .unwrap_or_else(|| "an http:// resource".into());
            let shown = if status.is_empty() {
                "unknown".to_owned()
            } else {
                status
            };
            plain(
                "mixed-content",
                if blocked { "error" } else { "warning" },
                if blocked {
                    "Insecure content was blocked on a secure page"
                } else {
                    "A secure page loaded insecure content"
                },
                format!("The HTTPS page asked for {insecure} over plain HTTP ({shown})."),
                "Load the resource over HTTPS.",
                vec![shown],
            )
        }
        "DeprecationIssue" => {
            let kind = text(field(details, "type"), 128).unwrap_or_else(|| "unknown".into());
            plain(
                "deprecation",
                "warning",
                "The page uses a deprecated feature",
                format!("Deprecated feature: {kind}. It may stop working in a future version."),
                "Move to the feature's replacement.",
                vec![kind],
            )
        }
        "HeavyAdIssue" => {
            let reason = text(field(details, "reason"), 128).unwrap_or_else(|| "unknown".into());
            plain(
                "heavy-ad",
                "warning",
                "An ad used too many resources",
                format!("The ad frame crossed a resource limit ({reason}) and may be unloaded."),
                "Reduce the ad's network and CPU use.",
                vec![reason],
            )
        }
        "BlockedByResponseIssue" => {
            let reason = text(field(details, "reason"), 128).unwrap_or_else(|| "unknown".into());
            plain(
                "blocked-by-response",
                "error",
                "A response was blocked by its headers",
                format!("The response's cross-origin headers blocked it ({reason})."),
                "Send Cross-Origin-Resource-Policy or the matching COEP/COOP headers.",
                vec![reason],
            )
        }
        "LowTextContrastIssue" => {
            let ratio =
                num(field(details, "contrastRatio")).map_or("?".to_owned(), |v| shown_number(&v));
            let threshold = num(field(details, "thresholdAA"))
                .map_or("the AA threshold".to_owned(), |v| shown_number(&v));
            plain(
                "low-contrast",
                "warning",
                "Text contrast is too low",
                format!("Contrast ratio {ratio} is below {threshold}."),
                "Darken the text or lighten its background.",
                Vec::new(),
            )
        }
        "QuirksModeIssue" => plain(
            "quirks-mode",
            "warning",
            "The page renders in quirks mode",
            "The document has no or an old doctype, so layout follows legacy rules.".into(),
            "Start the document with <!DOCTYPE html>.",
            Vec::new(),
        ),
        "GenericIssue" => {
            let kind = text(field(details, "errorType"), 128).unwrap_or_else(|| "unknown".into());
            plain(
                "generic",
                "warning",
                "The page has a problem DevTools flagged",
                format!("Issue: {kind}."),
                "Fix the flagged element or attribute.",
                vec![kind],
            )
        }
        _ => plain(
            "other",
            "info",
            "DevTools flagged an issue",
            format!("Issue type {code}."),
            "See the issue details.",
            Vec::new(),
        ),
    }
}

fn details_key(code: &str) -> Option<&'static str> {
    Some(match code {
        "CookieIssue" => "cookieIssueDetails",
        "CorsIssue" => "corsIssueDetails",
        "ContentSecurityPolicyIssue" => "contentSecurityPolicyIssueDetails",
        "MixedContentIssue" => "mixedContentIssueDetails",
        "DeprecationIssue" => "deprecationIssueDetails",
        "HeavyAdIssue" => "heavyAdIssueDetails",
        "BlockedByResponseIssue" => "blockedByResponseIssueDetails",
        "LowTextContrastIssue" => "lowTextContrastIssueDetails",
        "QuirksModeIssue" => "quirksModeIssueDetails",
        "GenericIssue" => "genericIssueDetails",
        _ => return None,
    })
}

pub fn describe_issue(raw: &Value) -> Option<Value> {
    let issue = raw.get("issue").filter(|i| i.is_object()).unwrap_or(raw);
    let code = text(field(Some(issue), "code"), 128)?;
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let all = field(Some(issue), "details");
    let details = match details_key(&code) {
        Some(key) => field(all, key),
        None => all,
    };
    let d = describe(&code, details);
    Some(json!({
        "code": code,
        "kind": d.kind,
        "severity": d.severity,
        "title": d.title,
        "explanation": d.explanation,
        "fix": d.fix,
        "reasons": d.reasons,
        "affected": affected_of(details),
    }))
}

pub fn describe_issues(raw: &[Value]) -> Value {
    let mut seen = HashSet::new();
    let mut issues: Vec<Value> = Vec::new();
    let mut dropped = 0;
    for item in raw {
        let Some(described) = describe_issue(item) else {
            continue;
        };
        let key = json!([
            described["code"],
            described["severity"],
            described["explanation"],
            described["reasons"],
            described["affected"]
        ])
        .to_string();
        if !seen.insert(key) {
            continue;
        }
        if issues.len() >= MAX_ISSUES {
            dropped += 1;
            continue;
        }
        issues.push(described);
    }
    let mut by_kind: BTreeMap<String, u64> = BTreeMap::new();
    for issue in &issues {
        *by_kind
            .entry(issue["kind"].as_str().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    let rank = |v: &Value| match v["severity"].as_str() {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    };
    issues.sort_by_key(rank);
    json!({ "issues": issues, "dropped": dropped, "byKind": by_kind })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_are_explained_like_the_old_app() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("fixtures/issues.json")).expect("fixture parses");
        for case in cases {
            let list = case["issues"].as_array().cloned().unwrap_or_default();
            assert_eq!(describe_issues(&list), case["result"], "{}", case["issues"]);
        }
    }
}
