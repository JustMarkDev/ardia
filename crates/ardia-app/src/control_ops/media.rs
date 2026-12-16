use ardia_ui::media::session::{MediaCommand, Playback, Session};
use serde_json::{Value, json};

use super::kit::{bad, now, tab_of};
use super::schema;
use super::table::{SocketMethod, method};
use crate::control_methods::eligible_tab;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn playback(p: Playback) -> &'static str {
    match p {
        Playback::None => "none",
        Playback::Paused => "paused",
        Playback::Playing => "playing",
    }
}

fn list(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let (sessions, pip): (
        Vec<(ardia_state::TabId, Session)>,
        std::collections::HashSet<ardia_state::TabId>,
    ) = {
        let bridge = c.bridge.lock();
        let book = &bridge.media.book;
        (
            book.sessions
                .iter()
                .map(|(t, s)| (t.clone(), s.clone()))
                .collect(),
            book.pip_open.clone(),
        )
    };
    let mut rows: Vec<(f64, Value)> = sessions
        .into_iter()
        .filter(|(tab, _)| eligible_tab(&s, tab.as_str()))
        .filter_map(|(tab, session)| {
            let window = s.tab(tab.as_str())?.window_id.clone();
            let n = &session.now;
            Some((
                session.played_at,
                json!({
                    "tab": tab,
                    "window": window,
                    "title": n.title,
                    "artist": n.artist,
                    "album": n.album,
                    "state": playback(n.playback),
                    "position": n.position,
                    "duration": n.duration,
                    "playbackRate": n.rate,
                    "volume": n.volume,
                    "pictureInPicture": pip.contains(&tab),
                    "playedAt": session.played_at,
                }),
            ))
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(Value::Array(rows.into_iter().map(|(_, row)| row).collect()))
}

fn control(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let t = tab_of(&s, p.get("tab"))?;
    let action = p.get("action").and_then(Value::as_str).unwrap_or_default();
    let seconds = p.get("seconds").and_then(Value::as_f64);
    let seeks = action == "seekBy" || action == "seekTo";
    if seeks != seconds.is_some() {
        return Err(bad(if seeks {
            format!("{action} needs seconds.")
        } else {
            format!("{action} takes no seconds.")
        }));
    }
    if action == "seekTo" && seconds.is_some_and(|s| s < 0.0) {
        return Err(bad("seekTo takes a position of 0 seconds or more."));
    }
    let command = match action {
        "play" => MediaCommand::Play,
        "toggle" => MediaCommand::Toggle,
        "next" => MediaCommand::Next,
        "previous" => MediaCommand::Previous,
        "seekBy" => MediaCommand::SeekBy(seconds.unwrap_or(0.0)),
        "seekTo" => MediaCommand::SeekTo(seconds.unwrap_or(0.0)),
        _ => MediaCommand::Pause,
    };
    c.send_media_command(&t.id, command);
    Ok(json!({ "ok": true }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "media.list", false, Now(list), "[{tab, window, title, artist, state, position, duration, …}]",
        "Tabs playing or paused media, with what's playing",
        schema::empty()
    },
    method! {
        "media.control", true, Now(control), "{ok}",
        "Play, pause, skip or seek a tab's media",
        schema::obj(json!({
            "tab": schema::tab(),
            "action": schema::one_of(&["play", "pause", "toggle", "next", "previous", "seekBy", "seekTo", "stop"], "What to do"),
            "seconds": {"type": "number", "minimum": -86400, "maximum": 864000, "description": "For seekBy (may be negative) and seekTo"}
        }), &["tab", "action"])
    },
];
