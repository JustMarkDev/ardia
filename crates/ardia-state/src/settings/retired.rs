use serde_json::Value;

use super::{Fields, SettingsMeta};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetiredValue {
    Bool(bool),
    Str(&'static str),
}

impl RetiredValue {
    pub fn matches(self, value: &Value) -> bool {
        match self {
            RetiredValue::Bool(expected) => value == &Value::Bool(expected),
            RetiredValue::Str(expected) => value.as_str() == Some(expected),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetiredDefault {
    pub key: &'static str,
    pub old: RetiredValue,
    pub applied: &'static str,
    pub waits_for_sync: bool,
}

pub const RETIRED_DEFAULTS: [RetiredDefault; 5] = [
    RetiredDefault {
        key: "hideToolbarWhileScrolling",
        old: RetiredValue::Bool(true),
        applied: "hideToolbarWhileScrolling:offByDefault",
        waits_for_sync: false,
    },
    RetiredDefault {
        key: "cmdClickCreatesTabGroup",
        old: RetiredValue::Bool(true),
        applied: "cmdClickCreatesTabGroup:offByDefault",
        waits_for_sync: true,
    },
    RetiredDefault {
        key: "unloadProfilesAfter",
        old: RetiredValue::Str("never"),
        applied: "unloadProfilesAfter:15mByDefault",
        waits_for_sync: false,
    },
    RetiredDefault {
        key: "sleepUnusedTabsAfter",
        old: RetiredValue::Str("never"),
        applied: "sleepUnusedTabsAfter:4hByDefault",
        waits_for_sync: false,
    },
    RetiredDefault {
        key: "pageScrollBars",
        old: RetiredValue::Str("system"),
        applied: "pageScrollBars:thinByDefault",
        waits_for_sync: false,
    },
];

pub fn with_retired_defaults(
    saved: &mut Fields,
    meta: &mut SettingsMeta,
    wait_for_sync: bool,
) -> bool {
    let mut changed = false;
    for retired in RETIRED_DEFAULTS {
        if meta.inferred.iter().any(|k| k == retired.applied) {
            continue;
        }
        let nobody_chose_old = saved
            .get(retired.key)
            .is_some_and(|value| retired.old.matches(value))
            && !meta.chosen_here(retired.key);
        if !nobody_chose_old {
            meta.inferred.push(retired.applied.to_owned());
            changed = true;
            continue;
        }
        if wait_for_sync && retired.waits_for_sync {
            continue;
        }
        saved.shift_remove(retired.key);
        meta.chosen.retain(|k| k != retired.key);
        meta.inferred.retain(|k| k != retired.key);
        meta.inferred.push(retired.applied.to_owned());
        changed = true;
    }
    changed
}
