use std::collections::HashSet;

use super::SleepVeto;

const OVERRIDDEN_BY_ASKING: [i32; 10] = [6, 7, 13, 14, 23, 25, 100, 101, 102, 103];

pub fn slept_past_soft_keeps(kept_by: &[i32]) -> bool {
    kept_by == [ardia_engine::KEPT_SLEPT_PAST_SOFT_KEEPS]
}

pub fn veto_field(veto: SleepVeto) -> Option<&'static str> {
    Some(match veto {
        SleepVeto::CliSession => "sleep_kept_cli_session",
        SleepVeto::Call => "sleep_kept_call",
        SleepVeto::LiveConnection => "sleep_kept_live_connection",
        SleepVeto::PictureInPicture => "sleep_kept_picture_in_picture",
        SleepVeto::Audible => "sleep_kept_audible",
        SleepVeto::RecentlyAudible => "sleep_kept_recently_audible",
        SleepVeto::FrequentlyUsed => "sleep_kept_frequently_used",
        SleepVeto::ReopenedSoon => "sleep_kept_reopened_soon",
        SleepVeto::TypedInput => "sleep_kept_typed_input",
        SleepVeto::PostedDocument => "sleep_kept_posted_document",
        SleepVeto::BeforeUnload => "sleep_kept_before_unload",
        SleepVeto::Download => "sleep_kept_download",
        SleepVeto::Other => "sleep_kept_other",
        SleepVeto::NotSleepable
        | SleepVeto::Shown
        | SleepVeto::RecentlySeen
        | SleepVeto::KeptRecently
        | SleepVeto::Loading => return None,
    })
}

fn engine_code_veto(code: i32) -> SleepVeto {
    match code {
        -1 => SleepVeto::NotSleepable,
        4 | 22 => SleepVeto::Shown,
        5 => SleepVeto::Audible,
        6 => SleepVeto::RecentlyAudible,
        7 => SleepVeto::RecentlySeen,
        8 => SleepVeto::PictureInPicture,
        15..=19 => SleepVeto::Call,
        26 | 27 => SleepVeto::TypedInput,
        100 => SleepVeto::PostedDocument,
        101 => SleepVeto::BeforeUnload,
        102 => SleepVeto::Download,
        103 => SleepVeto::CliSession,
        104 => SleepVeto::LiveConnection,
        _ => SleepVeto::Other,
    }
}

pub fn engine_veto(kept_by: &[i32]) -> Option<SleepVeto> {
    const ORDER: [SleepVeto; 13] = [
        SleepVeto::PostedDocument,
        SleepVeto::BeforeUnload,
        SleepVeto::TypedInput,
        SleepVeto::Download,
        SleepVeto::CliSession,
        SleepVeto::Call,
        SleepVeto::LiveConnection,
        SleepVeto::PictureInPicture,
        SleepVeto::Audible,
        SleepVeto::RecentlyAudible,
        SleepVeto::RecentlySeen,
        SleepVeto::Shown,
        SleepVeto::NotSleepable,
    ];
    if kept_by.is_empty() {
        return None;
    }
    let vetoes: HashSet<SleepVeto> = kept_by.iter().copied().map(engine_code_veto).collect();
    Some(
        ORDER
            .into_iter()
            .find(|veto| vetoes.contains(veto))
            .unwrap_or(SleepVeto::Other),
    )
}

pub fn kept_awake_reason(kept_by: &[i32]) -> &'static str {
    let Some(code) = kept_by
        .iter()
        .find(|code| !OVERRIDDEN_BY_ASKING.contains(code))
    else {
        return "other";
    };
    match code {
        -1 => "noPage",
        5 => "audio",
        8 => "pictureInPicture",
        15..=19 => "capturing",
        20 | 21 => "device",
        24 => "devTools",
        26 | 27 => "typedInput",
        100 => "postedDocument",
        101 => "beforeUnload",
        102 => "download",
        104 => "liveConnection",
        _ => "other",
    }
}

pub fn only_automatic_protections(kept_by: &[i32]) -> bool {
    !kept_by.is_empty()
        && kept_by
            .iter()
            .all(|code| OVERRIDDEN_BY_ASKING.contains(code))
}
