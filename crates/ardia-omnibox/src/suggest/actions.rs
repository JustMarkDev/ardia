use super::{CommandAction, is_subsequence};
use std::ops::Range;
use std::sync::Arc;

pub struct PreparedAction {
    action: CommandAction,
    names: Vec<ActionName>,
}

impl PreparedAction {
    pub fn new(action: CommandAction) -> Arc<Self> {
        let names = action_names(&action);
        Arc::new(Self { action, names })
    }

    pub fn action(&self) -> &CommandAction {
        &self.action
    }
}

struct ActionName {
    lower: String,
    words: Vec<Range<usize>>,
    plain: String,
}

fn action_names(action: &CommandAction) -> Vec<ActionName> {
    std::iter::once(&action.title)
        .chain(&action.keywords)
        .map(|name| {
            let lower = name.to_lowercase();
            let mut plain = String::with_capacity(lower.len());
            let mut words = Vec::new();
            for word in lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|word| !word.is_empty())
            {
                let start = plain.len();
                plain.push_str(word);
                words.push(start..plain.len());
            }
            ActionName {
                lower,
                words,
                plain,
            }
        })
        .collect()
}

fn fuzzy_score(q: &str, tokens: &[&str], name: &ActionName) -> f64 {
    let ActionName {
        lower: t,
        words,
        plain,
    } = name;
    if t == q {
        return 1000.0;
    }
    let mut score = if t.starts_with(q) { 200.0 } else { 0.0 };
    for token in tokens {
        if let Some(i) = words
            .iter()
            .position(|w| plain[w.clone()].starts_with(token))
        {
            score += 60.0 + token.len() as f64 * 4.0 - i as f64 * 2.0;
        } else if token.len() >= 3 && t.contains(token) {
            score += 25.0 + token.len() as f64;
        } else if token.len() >= 2 && is_subsequence(token, plain) {
            score += 8.0;
        } else {
            return 0.0;
        }
    }
    score - words.len() as f64
}

pub fn match_actions<'a>(
    query: &str,
    actions: &'a [CommandAction],
    limit: usize,
) -> Vec<(&'a CommandAction, f64, bool)> {
    match_command_actions(query, actions, &[], limit)
}

pub(super) fn match_command_actions<'a>(
    query: &str,
    actions: &'a [CommandAction],
    prepared: &'a [Arc<PreparedAction>],
    limit: usize,
) -> Vec<(&'a CommandAction, f64, bool)> {
    let q = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if q.chars().count() < 2 {
        return Vec::new();
    }
    let tokens: Vec<&str> = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut hits: Vec<(&CommandAction, f64, bool)> = actions
        .iter()
        .map(|action| (action, None))
        .chain(prepared.iter().map(|p| (&p.action, Some(&p.names))))
        .filter_map(|(action, names)| {
            let fallback;
            let names = match names {
                Some(names) => names,
                None => {
                    fallback = action_names(action);
                    &fallback
                }
            };
            let mut exact = false;
            let score = names
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    exact |= name.lower == q;
                    fuzzy_score(&q, &tokens, name) - if i > 0 { 5.0 } else { 0.0 }
                })
                .fold(f64::NEG_INFINITY, f64::max);
            (score > 0.0).then_some((action, score, exact))
        })
        .collect();
    hits.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.total_cmp(&a.1)));
    hits.truncate(limit);
    hits
}
