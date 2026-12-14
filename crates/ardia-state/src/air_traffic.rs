use crate::ids::{ProfileId, RuleId};
use crate::macros::string_enum;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use ardia_browsing_core::air_traffic::{
    LinkCondition, MatchSpec, decode_uri, glob_matches, is_wildcard_pattern, link_destination,
    link_text_problem, matches_url, parse_match_pattern, pattern_problem, site_host,
};

pub const DOCUMENT: &str = "air-traffic.json";
pub const VERSION: u64 = 2;
pub const MAX_RULES: usize = 100;

string_enum!(OpenAs { Tab = "tab", Window = "window", LittleArdia = "littleArdia" } default Tab);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSource {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceApp {
    pub bundle_id: Option<String>,
    pub name: String,
}

impl SourceApp {
    fn from_value(value: &Value) -> Option<SourceApp> {
        let fields = value.as_object()?;
        let name = fields.get("name")?.as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        let bundle_id = match fields.get("bundleId") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if !id.trim().is_empty() => Some(id.clone()),
            Some(_) => return None,
        };
        Some(SourceApp {
            bundle_id,
            name: name.to_owned(),
        })
    }

    fn matches(&self, source: &LinkSource) -> bool {
        let want = self
            .bundle_id
            .as_deref()
            .unwrap_or(&self.name)
            .to_lowercase();
        [source.bundle_id.as_deref(), source.app_name.as_deref()]
            .into_iter()
            .flatten()
            .any(|given| given.to_lowercase() == want)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub profile_id: Option<ProfileId>,
    pub open: OpenAs,
    pub group_key: Option<String>,
}

impl Target {
    fn cleaned(self) -> Target {
        let keeps_group =
            self.group_key.is_some() && self.profile_id.is_some() && self.open == OpenAs::Tab;
        Target {
            group_key: self.group_key.filter(|_| keeps_group),
            ..self
        }
    }

    fn from_fields(fields: &Map<String, Value>) -> Option<Target> {
        let profile_id = match fields.get("profileId")? {
            Value::Null => None,
            Value::String(id) if !id.is_empty() => Some(ProfileId::new(id)),
            _ => return None,
        };
        let open = OpenAs::from_key(fields.get("open")?.as_str()?)?;
        let group_key = fields
            .get("groupKey")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Some(
            Target {
                profile_id,
                open,
                group_key,
            }
            .cleaned(),
        )
    }

    fn write(&self, out: &mut Map<String, Value>) {
        out.insert(
            "profileId".into(),
            self.profile_id
                .as_ref()
                .map_or(Value::Null, |p| Value::from(p.as_str())),
        );
        out.insert("open".into(), self.open.key().into());
        if let Some(group) = &self.group_key {
            out.insert("groupKey".into(), group.clone().into());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub enabled: bool,
    pub from: Option<SourceApp>,
    pub when: LinkCondition,
    pub target: Target,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AirTrafficConfig {
    pub rules: Vec<Rule>,
    pub fallback: Option<Target>,
    pub fallback_chosen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoutedBy {
    Rule(RuleId),
    Fallback,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub by: RoutedBy,
    pub target: Target,
}

fn condition_from_value(value: &Value) -> Option<LinkCondition> {
    let fields = value.as_object()?;
    let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_owned);
    let condition = match fields.get("kind")?.as_str()? {
        "any" => LinkCondition::Any,
        "site" => LinkCondition::Site(text("host")?),
        "pattern" => LinkCondition::Pattern(text("pattern")?),
        "contains" => LinkCondition::Contains(text("text")?),
        "equals" => LinkCondition::Equals(text("text")?),
        _ => return None,
    };
    condition.is_valid().then_some(condition)
}

fn condition_to_value(condition: &LinkCondition) -> Value {
    match condition {
        LinkCondition::Any => json!({"kind": "any"}),
        LinkCondition::Site(host) => json!({"kind": "site", "host": host}),
        LinkCondition::Pattern(pattern) => json!({"kind": "pattern", "pattern": pattern}),
        LinkCondition::Contains(text) => json!({"kind": "contains", "text": text}),
        LinkCondition::Equals(text) => json!({"kind": "equals", "text": text}),
    }
}

impl Rule {
    fn from_value(value: &Value) -> Option<Rule> {
        let fields = value.as_object()?;
        let id = fields.get("id")?.as_str().filter(|id| !id.is_empty())?;
        let enabled = fields.get("enabled")?.as_bool()?;
        let from = match fields.get("from") {
            Some(Value::Null) => None,
            Some(app) => Some(SourceApp::from_value(app)?),
            None => return None,
        };
        Some(Rule {
            id: RuleId::new(id),
            enabled,
            from,
            when: condition_from_value(fields.get("when")?)?,
            target: Target::from_fields(fields)?,
        })
    }

    fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), self.id.as_str().into());
        out.insert("enabled".into(), self.enabled.into());
        out.insert(
            "from".into(),
            serde_json::to_value(&self.from).unwrap_or(Value::Null),
        );
        out.insert("when".into(), condition_to_value(&self.when));
        self.target.write(&mut out);
        Value::Object(out)
    }
}

impl AirTrafficConfig {
    pub fn from_value(doc: &Value) -> AirTrafficConfig {
        let mut seen = std::collections::HashSet::new();
        let rules = doc
            .get("rules")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(Rule::from_value)
                    .filter(|r| seen.insert(r.id.clone()))
                    .take(MAX_RULES)
                    .collect()
            })
            .unwrap_or_default();
        let fallback = doc
            .get("fallback")
            .and_then(Value::as_object)
            .and_then(Target::from_fields);
        AirTrafficConfig {
            rules,
            fallback,
            fallback_chosen: doc.get("fallbackChosen") == Some(&Value::Bool(true)),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert(
            "rules".into(),
            Value::Array(self.rules.iter().map(Rule::to_value).collect()),
        );
        out.insert(
            "fallback".into(),
            self.fallback.as_ref().map_or(Value::Null, |t| {
                let mut target = Map::new();
                t.write(&mut target);
                Value::Object(target)
            }),
        );
        if self.fallback_chosen {
            out.insert("fallbackChosen".into(), true.into());
        }
        out.insert("version".into(), VERSION.into());
        Value::Object(out)
    }

    pub fn holds_links(&self) -> bool {
        self.fallback.is_some() || self.rules.iter().any(|r| r.enabled)
    }

    pub fn route(
        &self,
        href: &str,
        source: &LinkSource,
        usable: impl Fn(&ProfileId, Option<&str>) -> bool,
    ) -> Option<Route> {
        let target_usable = |t: &Target| t.profile_id.as_ref().is_none_or(|p| usable(p, None));
        let resolved = |t: &Target| Target {
            group_key: t
                .group_key
                .clone()
                .filter(|g| t.profile_id.as_ref().is_some_and(|p| usable(p, Some(g)))),
            ..t.clone()
        };
        let rule = self.rules.iter().find(|r| {
            r.enabled
                && r.from.as_ref().is_none_or(|app| app.matches(source))
                && r.when.matches(href)
                && target_usable(&r.target)
        });
        if let Some(rule) = rule {
            return Some(Route {
                by: RoutedBy::Rule(rule.id.clone()),
                target: resolved(&rule.target),
            });
        }
        self.fallback
            .as_ref()
            .filter(|t| target_usable(t))
            .map(|t| Route {
                by: RoutedBy::Fallback,
                target: resolved(t),
            })
    }

    pub fn add(&mut self, rule: Rule) -> Result<(), &'static str> {
        if self.rules.len() >= MAX_RULES {
            return Err("full");
        }
        if self.rules.iter().any(|r| r.id == rule.id) {
            return Err("exists");
        }
        self.rules.push(Rule {
            target: rule.target.clone().cleaned(),
            ..rule
        });
        Ok(())
    }

    pub fn place(&mut self, id: &str, index: usize) -> bool {
        let Some(from) = self.rules.iter().position(|r| r.id == id) else {
            return false;
        };
        let to = index.min(self.rules.len() - 1);
        if from == to {
            return false;
        }
        let rule = self.rules.remove(from);
        self.rules.insert(to, rule);
        true
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| r.id != id);
        before != self.rules.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usable(p: &ProfileId, group: Option<&str>) -> bool {
        p.as_str() != "gone" && group.is_none_or(|g| g == "g-live")
    }

    fn slack() -> LinkSource {
        LinkSource {
            bundle_id: Some("com.tinyspeck.slackmacgap".into()),
            app_name: Some("Slack".into()),
        }
    }

    fn doc() -> Value {
        json!({
            "version": 2,
            "rules": [
                {"id": "r1", "enabled": true, "from": {"bundleId": "com.tinyspeck.slackmacgap", "name": "Slack"}, "when": {"kind": "site", "host": "github.com"}, "profileId": "work", "open": "tab", "groupKey": "g-live"},
                {"id": "r2", "enabled": false, "from": null, "when": {"kind": "any"}, "profileId": "personal", "open": "window"},
                {"id": "r3", "enabled": true, "from": null, "when": {"kind": "pattern", "pattern": "*figma*"}, "profileId": "gone", "open": "tab"},
                {"id": "r4", "enabled": true, "from": null, "when": {"kind": "pattern", "pattern": "https://*.example.com/docs/*"}, "profileId": null, "open": "littleArdia"},
                {"id": "r1", "enabled": true, "from": null, "when": {"kind": "any"}, "profileId": "dupe", "open": "tab"},
                {"id": "bad", "enabled": true, "from": null, "when": {"kind": "contains", "text": "/"}, "profileId": "x", "open": "tab"},
                {"id": "r5", "enabled": true, "from": null, "when": {"kind": "equals", "text": "news.ycombinator.com/item"}, "profileId": "reading", "open": "window", "groupKey": "dropped"}
            ],
            "fallback": {"profileId": "personal", "open": "littleArdia"},
            "fallbackChosen": true
        })
    }

    #[test]
    fn config_parses_validates_and_round_trips() {
        let config = AirTrafficConfig::from_value(&doc());
        assert_eq!(
            config
                .rules
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["r1", "r2", "r3", "r4", "r5"]
        );
        assert_eq!(config.rules[4].target.group_key, None);
        assert!(config.fallback_chosen && config.holds_links());
        assert_eq!(AirTrafficConfig::from_value(&config.to_value()), config);
        assert_eq!(
            AirTrafficConfig::from_value(&json!(null)),
            AirTrafficConfig::default()
        );
    }

    #[test]
    fn rules_route_by_app_site_pattern_and_exact_page() {
        let config = AirTrafficConfig::from_value(&doc());
        let route = config
            .route("https://docs.github.com/x", &slack(), usable)
            .unwrap();
        assert_eq!(route.by, RoutedBy::Rule(RuleId::new("r1")));
        assert_eq!(route.target.group_key.as_deref(), Some("g-live"));
        let mail = LinkSource {
            bundle_id: Some("com.apple.mail".into()),
            app_name: Some("Mail".into()),
        };
        assert_eq!(
            config
                .route("https://github.com/", &mail, usable)
                .unwrap()
                .by,
            RoutedBy::Fallback
        );
        assert_eq!(
            config
                .route("https://www.figma.com/file/x", &mail, usable)
                .unwrap()
                .by,
            RoutedBy::Fallback
        );
        let docs = config
            .route("https://api.example.com/docs/v1", &mail, usable)
            .unwrap();
        assert_eq!(
            (docs.by, docs.target.open),
            (RoutedBy::Rule(RuleId::new("r4")), OpenAs::LittleArdia)
        );
        assert_eq!(
            config
                .route("https://news.ycombinator.com/item/?id=1", &mail, usable)
                .unwrap()
                .by,
            RoutedBy::Rule(RuleId::new("r5"))
        );
        assert_eq!(
            config
                .route("https://news.ycombinator.com/items", &mail, usable)
                .unwrap()
                .by,
            RoutedBy::Fallback
        );
        assert_eq!(
            AirTrafficConfig::default().route("https://x", &mail, usable),
            None
        );
    }

    #[test]
    fn rule_lists_are_bounded_and_reorderable() {
        let mut config = AirTrafficConfig::default();
        for i in 0..MAX_RULES {
            config
                .add(Rule {
                    id: RuleId::new(format!("r{i}")),
                    enabled: true,
                    from: None,
                    when: LinkCondition::Any,
                    target: Target {
                        profile_id: None,
                        open: OpenAs::Tab,
                        group_key: None,
                    },
                })
                .unwrap();
        }
        let extra = Rule {
            id: RuleId::new("x"),
            enabled: true,
            from: None,
            when: LinkCondition::Any,
            target: Target {
                profile_id: None,
                open: OpenAs::Tab,
                group_key: None,
            },
        };
        assert_eq!(config.add(extra), Err("full"));
        assert!(config.place("r99", 0));
        assert_eq!(config.rules[0].id.as_str(), "r99");
        assert!(config.remove("r99"));
        assert!(!config.remove("r99"));
    }
}
