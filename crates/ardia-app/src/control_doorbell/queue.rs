use std::collections::{HashSet, VecDeque};

use super::{Ask, ONCE_CHOICES, ONLY_ONCE, Outcome, REMEMBER_CHOICES, WHAT_IT_CAN_DO};
use crate::control_peer::plain;

const CONTROLS: &[(char, char)] = &[
    ('\u{0000}', '\u{001f}'),
    ('\u{007f}', '\u{009f}'),
    ('\u{061c}', '\u{061c}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{2028}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
];

pub fn prompt_text(text: &str, limit: usize) -> String {
    let kept: Vec<char> = text
        .chars()
        .filter(|c| !CONTROLS.iter().any(|(lo, hi)| (lo..=hi).contains(&c)))
        .take(limit.saturating_add(1))
        .collect();
    if kept.len() > limit {
        let mut cut: String = kept[..limit.saturating_sub(1)].iter().collect();
        cut.push('…');
        cut
    } else {
        kept.into_iter().collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub ask: u64,
    pub name: String,
    pub signed_by: String,
    pub path: String,
    pub identifier: String,
    pub remember: bool,
    pub deadline: f64,
    pub(crate) asked_under: crate::counted::Carried,
}

impl Question {
    pub(super) fn of(ask: &Ask) -> Self {
        Self {
            ask: ask.id,
            name: ask.peer.name(),
            signed_by: ask.peer.signed_by(),
            path: ask
                .peer
                .path
                .as_deref()
                .map(|p| plain(p, 300))
                .unwrap_or_default(),
            identifier: ask
                .peer
                .identifier
                .as_deref()
                .map(|i| plain(i, 120))
                .unwrap_or_default(),
            remember: ask.key.is_some(),
            deadline: ask.deadline,
            asked_under: ask.asked_under.clone(),
        }
    }

    pub fn choices(&self) -> &'static [(&'static str, Outcome)] {
        if self.remember {
            REMEMBER_CHOICES
        } else {
            ONCE_CHOICES
        }
    }

    pub fn titles(&self) -> Vec<&'static str> {
        self.choices().iter().map(|(title, _)| *title).collect()
    }

    pub fn cancel_choice(&self) -> usize {
        self.choices().len() - 1
    }

    pub fn message(&self) -> String {
        let who = format!(
            "“{}”: {}",
            prompt_text(&self.name, 64),
            prompt_text(&self.signed_by, 120)
        );
        let path = prompt_text(&self.path, 300);
        let who = if path.is_empty() {
            who
        } else {
            format!("{who}\n{path}")
        };
        let mut lines = vec![who, WHAT_IT_CAN_DO.to_owned()];
        if !self.remember {
            lines.push(ONLY_ONCE.to_owned());
        }
        lines.join("\n\n")
    }

    pub fn answer_for(&self, result: PromptResult) -> Option<Outcome> {
        match result {
            PromptResult::Unshown => Some(Outcome::Unshown),
            PromptResult::Chose(choice) => choice
                .and_then(|i| self.choices().get(i))
                .map(|(_, outcome)| *outcome),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptResult {
    Chose(Option<usize>),
    Unshown,
}

#[derive(Debug, Default)]
pub struct PromptQueue {
    queued: VecDeque<Question>,
    showing: Option<Question>,
    ended: HashSet<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PromptStep {
    Show(Question),
    Dismiss(u64),
    Answer(u64, Outcome),
}

impl PromptQueue {
    pub fn asked(&mut self, question: Question, now: f64) -> Vec<PromptStep> {
        self.queued.push_back(question);
        self.pump(now)
    }

    pub fn ended(&mut self, ask: u64) -> Vec<PromptStep> {
        if let Some(at) = self.queued.iter().position(|q| q.ask == ask) {
            self.queued.remove(at);
            return Vec::new();
        }
        if self.showing.as_ref().is_some_and(|q| q.ask == ask) && self.ended.insert(ask) {
            return vec![PromptStep::Dismiss(ask)];
        }
        Vec::new()
    }

    pub fn answered(&mut self, ask: u64, result: PromptResult, now: f64) -> Vec<PromptStep> {
        let Some(question) = self.showing.take_if(|q| q.ask == ask) else {
            return Vec::new();
        };
        let mut steps = Vec::new();
        if !self.ended.remove(&ask)
            && let Some(outcome) = question.answer_for(result)
        {
            steps.push(PromptStep::Answer(ask, outcome));
        }
        steps.extend(self.pump(now));
        steps
    }

    pub fn showing(&self) -> Option<u64> {
        self.showing.as_ref().map(|q| q.ask)
    }

    fn pump(&mut self, now: f64) -> Vec<PromptStep> {
        if self.showing.is_some() {
            return Vec::new();
        }
        while let Some(next) = self.queued.pop_front() {
            if next.deadline <= now {
                continue;
            }
            self.showing = Some(next.clone());
            return vec![PromptStep::Show(next)];
        }
        Vec::new()
    }
}
