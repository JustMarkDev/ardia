use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkHookState {
    Active,
    Approved,
    Waiting,
    Off,
}

impl LinkHookState {
    pub fn label(self) -> &'static str {
        match self {
            LinkHookState::Active => "On",
            LinkHookState::Approved => "Approved",
            LinkHookState::Waiting => "Waiting for approval",
            LinkHookState::Off => "Off",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkHookRow {
    pub name: String,
    pub from: Vec<String>,
    pub patterns: Vec<String>,
    pub answer: LinkHookAnswer,
    pub state: LinkHookState,
}

impl LinkHookRow {
    pub fn summary(&self) -> String {
        let from = if self.from.is_empty() {
            "Any app".to_owned()
        } else {
            format!("From {}", self.from.join(", "))
        };
        let links = if self.patterns.is_empty() {
            "any link".to_owned()
        } else {
            self.patterns.join(", ")
        };
        format!(
            "{from} \u{b7} {links} \u{2192} {} \u{b7} {}",
            self.answer.summary(),
            self.state.label()
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkHookAnswer {
    Drop,
    Ask(String),
    Route(Route),
}

impl LinkHookAnswer {
    fn from_hook(hook: &HookSpec) -> Self {
        if let Some(program) = &hook.program {
            return Self::Ask(program.first().cloned().unwrap_or_default());
        }
        if hook.rules.as_ref().is_some_and(|rules| rules.drop) {
            return Self::Drop;
        }
        Self::Route(
            hook.rules
                .as_ref()
                .and_then(|rules| rules.route.clone())
                .unwrap_or(Route {
                    profile: None,
                    open: None,
                }),
        )
    }

    fn summary(&self) -> String {
        match self {
            Self::Drop => "drops it".into(),
            Self::Ask(program) => format!("asks {program}"),
            Self::Route(route) => [
                route.profile.as_ref().map(|p| format!("profile {p}")),
                route.open.clone(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", "),
        }
    }
}

pub fn link_hook_rows(hooks: &[HookSpec], approvals: &Approvals) -> Vec<LinkHookRow> {
    hooks
        .iter()
        .filter(|h| h.decide.as_deref() == Some("link.opening"))
        .map(|hook| {
            let state = match approval_for(hook) {
                None => LinkHookState::Active,
                Some(rule) if approvals.is_approved(&rule.key) => LinkHookState::Approved,
                Some(rule) if approvals.dismissed.contains(&rule.key) => LinkHookState::Off,
                Some(_) => LinkHookState::Waiting,
            };
            LinkHookRow {
                name: hook.name.clone(),
                from: hook.from.clone(),
                patterns: hook.patterns.clone(),
                answer: LinkHookAnswer::from_hook(hook),
                state,
            }
        })
        .collect()
}
