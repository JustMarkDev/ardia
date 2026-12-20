use ardia_state::BrowserState;
use serde_json::{Map, Value, json};

use super::{DAY_MS, HOUR_MS, MINUTE_MS, Usage, bucket};
use crate::premain::Premain;

pub fn ago(ms: i64) -> &'static str {
    bucket(
        ms,
        &[
            (MINUTE_MS, "<1m"),
            (10 * MINUTE_MS, "<10m"),
            (HOUR_MS, "<1h"),
            (8 * HOUR_MS, "<8h"),
            (DAY_MS, "<1d"),
            (7 * DAY_MS, "<7d"),
        ],
        "7d+",
    )
}

pub fn cold_nth_bucket(nth: Option<i64>) -> Option<&'static str> {
    match nth? {
        n if n < 1 => None,
        1 => Some("1"),
        2 => Some("2"),
        _ => Some("3+"),
    }
}

pub fn version_age_bucket(since: Option<i64>, at: i64) -> Option<&'static str> {
    let since = since.filter(|s| at >= *s)?;
    let age = at - since;
    Some(if age < DAY_MS {
        "<1d"
    } else if age < 2 * DAY_MS {
        "<2d"
    } else if age < 4 * DAY_MS {
        "<4d"
    } else if age < 7 * DAY_MS {
        "<7d"
    } else {
        "7d+"
    })
}

pub struct LaunchInput {
    pub t0: i64,
    pub premain: Option<Premain>,
    pub main: Option<(i64, Option<Usage>)>,
    pub engine: Option<(i64, Option<Usage>)>,
    pub first_window: Option<i64>,
    pub tabs: usize,
    pub windows: usize,
    pub history: usize,
    pub oldest_visit: Option<i64>,
    pub boot_time: Option<i64>,
    pub session: ardia_telemetry::ClientSession,
    pub load_1m: Option<f64>,
    pub launched_hidden: bool,
    pub update_prewarm: Option<PrewarmRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrewarmRecord {
    pub status: i64,
    pub at_ms: i64,
    pub ms: i64,
}

impl PrewarmRecord {
    pub fn label(self) -> &'static str {
        if self.status == 0 { "done" } else { "failed" }
    }
}

pub fn launch_mark_ms(t0: i64, at: Option<i64>) -> Option<i64> {
    at.map(|at| at - t0)
        .filter(|d| (0..10 * MINUTE_MS).contains(d))
}

pub fn launch_properties(input: &LaunchInput) -> Map<String, Value> {
    let t0 = input.t0;
    let ms = |at: Option<i64>| {
        at.map(|at| at - t0)
            .filter(|d| (0..10 * MINUTE_MS).contains(d))
    };
    let usage = |mark: Option<(i64, Option<Usage>)>| mark.and_then(|(_, usage)| usage);
    let session = &input.session;
    let mut props = Map::new();
    props.insert("launch_ms".into(), json!(ms(input.first_window)));
    props.insert("main_ms".into(), json!(ms(input.main.map(|m| m.0))));
    let premain = crate::premain::fields(input.premain);
    props.insert("premain_ms".into(), json!(premain.premain_ms));
    props.insert("premain_offcpu_ms".into(), json!(premain.premain_offcpu_ms));
    props.insert("engine_ms".into(), json!(ms(input.engine.map(|m| m.0))));
    props.insert("tabs".into(), json!(input.tabs));
    props.insert("windows".into(), json!(input.windows.min(10)));
    props.insert(
        "history".into(),
        json!(bucket(
            input.history as i64,
            &[
                (0, "0"),
                (99, "<100"),
                (999, "<1k"),
                (4_999, "<5k"),
                (19_999, "<20k"),
                (99_999, "<100k")
            ],
            "100k+"
        )),
    );
    props.insert(
        "history_oldest".into(),
        json!(
            input
                .oldest_visit
                .filter(|oldest| *oldest > 0 && *oldest <= t0)
                .map(|oldest| bucket(
                    t0 - oldest,
                    &[
                        (30 * DAY_MS, "<30d"),
                        (91 * DAY_MS, "<91d"),
                        (365 * DAY_MS, "<1y"),
                        (3 * 365 * DAY_MS, "<3y")
                    ],
                    "3y+"
                ))
        ),
    );
    props.insert(
        "cold".into(),
        json!(match (input.boot_time, session.last_launch_at) {
            (Some(boot), Some(last)) => Some(last < boot),
            _ => None,
        }),
    );
    props.insert("first_of_version".into(), json!(session.first_of_version));
    props.insert("cold_nth".into(), json!(cold_nth_bucket(session.cold_nth)));
    props.insert(
        "version_age".into(),
        json!(version_age_bucket(session.version_since, t0)),
    );
    props.insert(
        "update_prewarm".into(),
        json!(
            session
                .first_of_version
                .then(|| { input.update_prewarm.map_or("none", PrewarmRecord::label) })
        ),
    );
    props.insert(
        "update_prewarm_ago".into(),
        json!(
            input
                .update_prewarm
                .filter(|record| session.first_of_version && record.at_ms > 0 && record.at_ms <= t0)
                .map(|record| ago(t0 - record.at_ms))
        ),
    );
    let since_quit = match (session.last_quit_at, session.last_launch_at) {
        (Some(quit), last) if last.is_none_or(|last| quit >= last) => ago(t0 - quit),
        (_, Some(_)) => "unclean",
        _ => "unknown",
    };
    props.insert("since_quit".into(), json!(since_quit));
    props.insert("load_1m".into(), json!(input.load_1m));
    for (fields, mark) in [
        (
            ["main_page_ins", "main_block_reads", "main_cpu_ms"],
            input.main,
        ),
        (
            ["engine_page_ins", "engine_block_reads", "engine_cpu_ms"],
            input.engine,
        ),
    ] {
        let used = usage(mark);
        let [page_ins, block_reads, cpu_ms] = fields;
        props.insert(page_ins.into(), json!(used.and_then(|u| u.page_ins)));
        props.insert(block_reads.into(), json!(used.and_then(|u| u.block_reads)));
        props.insert(cpu_ms.into(), json!(used.map(|u| u.cpu_ms)));
    }
    props.insert("launched_hidden".into(), json!(input.launched_hidden));
    props.insert("launch_source".into(), Value::Null);
    props.insert(
        "since_boot".into(),
        json!(input.boot_time.map_or("unknown", |boot| bucket(
            t0 - boot,
            &[
                (2 * MINUTE_MS, "<2m"),
                (10 * MINUTE_MS, "<10m"),
                (HOUR_MS, "<1h"),
                (DAY_MS, "<1d")
            ],
            "1d+"
        ))),
    );
    props
}

pub(super) fn history_shape(state: &BrowserState) -> (usize, Option<i64>) {
    let mut total = 0;
    let mut oldest: Option<i64> = None;
    for history in state.history.values() {
        total += history.len();
        for entry in history.entries() {
            if entry.last_visit > 0 {
                oldest = Some(oldest.map_or(entry.last_visit, |o| o.min(entry.last_visit)));
            }
        }
    }
    (total, oldest)
}
