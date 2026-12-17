use std::collections::VecDeque;

use serde_json::Value;

pub(super) struct NativeInput {
    pub(super) kind: &'static str,
    pub(super) event_at_ms: f64,
}

#[derive(Default)]
pub(super) struct RecentInputs(VecDeque<NativeInput>);

impl RecentInputs {
    pub(super) fn note(&mut self, input: NativeInput) {
        if self.0.len() == 32 {
            self.0.pop_front();
        }
        self.0.push_back(input);
    }

    pub(super) fn confirm(&mut self, result: &Value) -> bool {
        const MATCH_TOLERANCE_MS: f64 = 25.0;
        let Some(kind) = result.get("input").and_then(Value::as_str) else {
            return false;
        };
        let Some(event_at_ms) = result.get("inputAtMs").and_then(Value::as_f64) else {
            return false;
        };
        let matched = self
            .0
            .iter()
            .enumerate()
            .filter(|(_, input)| input.kind == kind)
            .map(|(index, input)| (index, (input.event_at_ms - event_at_ms).abs()))
            .filter(|(_, difference)| *difference <= MATCH_TOLERANCE_MS)
            .min_by(|(_, left), (_, right)| left.total_cmp(right));
        matched
            .and_then(|(index, _)| self.0.remove(index))
            .is_some()
    }
}
