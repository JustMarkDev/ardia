use std::cell::RefCell;

use ardia_engine::NativeViewHandle;
use serde_json::Value;

#[cfg(any(target_os = "macos", test))]
mod inputs;
#[cfg(all(target_os = "macos", not(test)))]
#[path = "pick/macos.rs"]
mod platform;
#[cfg(any(not(target_os = "macos"), test))]
#[path = "pick/fallback.rs"]
mod platform;

#[derive(Default)]
struct Confirmation {
    generation: u64,
    active: Option<u64>,
    observer: platform::Observer,
}

impl Confirmation {
    fn arm(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.active = Some(self.generation);
        self.generation
    }

    fn take(&mut self, generation: u64, result: Option<&Value>) -> bool {
        if self.active != Some(generation) {
            return false;
        }
        self.active = None;
        self.observer.take(result)
    }
}

thread_local! {
    static CONFIRMATION: RefCell<Confirmation> = RefCell::new(Confirmation::default());
}

pub fn arm(page: Option<NativeViewHandle>) -> u64 {
    CONFIRMATION.with(|current| {
        let mut current = current.borrow_mut();
        current.observer.arm(page);
        current.arm()
    })
}

pub fn take(generation: u64, result: Option<&Value>) -> bool {
    CONFIRMATION.with(|current| current.borrow_mut().take(generation, result))
}

#[cfg(test)]
mod tests {
    use super::Confirmation;
    use super::inputs::{NativeInput, RecentInputs};

    #[test]
    fn a_delayed_reply_matches_the_original_input_even_after_a_second_click() {
        use serde_json::json;

        let mut inputs = RecentInputs::default();
        inputs.note(NativeInput {
            kind: "click",
            event_at_ms: 1_795_000_000_200.0,
        });
        inputs.note(NativeInput {
            kind: "click",
            event_at_ms: 1_795_000_000_216.0,
        });
        let first = json!({"input":"click", "inputAtMs":1_795_000_000_202.0});
        let second = json!({"input":"click", "inputAtMs":1_795_000_000_229.0});

        assert!(inputs.confirm(&first));
        assert!(inputs.confirm(&second));
        assert!(!inputs.confirm(&first));
    }

    #[test]
    fn a_reply_needs_a_matching_native_event_kind_and_timestamp() {
        use serde_json::json;

        let mut inputs = RecentInputs::default();
        inputs.note(NativeInput {
            kind: "return",
            event_at_ms: 1_795_000_000_200.0,
        });
        assert!(!inputs.confirm(&json!({"input":"click", "inputAtMs":1_795_000_000_200.0})));
        assert!(!inputs.confirm(&json!({"input":"return", "inputAtMs":1_795_000_000_500.0})));
        assert!(inputs.confirm(&json!({"input":"return", "inputAtMs":1_795_000_000_203.0})));
    }

    #[test]
    fn an_armed_pick_consumes_only_its_confirmation() {
        let mut state = Confirmation::default();
        let first = state.arm();
        assert!(state.take(first, None));
        assert!(!state.take(first, None));

        let older = state.arm();
        let current = state.arm();
        assert!(!state.take(older, None));
        assert!(state.take(current, None));
        assert!(!state.take(current, None));
    }
}
