use super::*;

pub(in crate::import_run) fn decrypted<T>(
    outcome: crate::import_readers::chromium_secrets::Outcome<T>,
    word: &str,
    browser: &str,
    read: &mut ReadProfile,
) -> Result<Vec<T>, String> {
    if outcome.undecryptable == 0 {
        return Ok(outcome.items);
    }
    read.secrets_left += 1;
    ardia_telemetry::counts::add(
        if word == "password" {
            "import_passwords_undecryptable"
        } else {
            "import_cookies_undecryptable"
        },
        outcome.undecryptable as u64,
    );
    if outcome.items.is_empty() {
        return Err(format!("The {browser} key didn't decrypt any {word}s"));
    }
    read.notes.push(format!(
        "{} couldn't be decrypted.",
        plural(outcome.undecryptable, word)
    ));
    Ok(outcome.items)
}

pub(super) fn read_secrets(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    key: &Result<crate::import_readers::chromium_secrets::Key, String>,
    cancel: &AtomicBool,
    read: &mut ReadProfile,
) {
    use crate::import_readers::chromium_secrets;
    let path = Path::new(&profile.path);
    let now = ardia_state::store::now_ms() as f64;
    let browser = plan.source_name.clone();
    let has = |kind: &str| crate::import::chromium_reads(path, kind);
    if wants(plan, "passwords") && !cancel.load(Ordering::Acquire) {
        let found = if_present(
            || has("passwords"),
            || match key {
                Ok(key) => chromium_secrets::logins(path, key, cancel)
                    .and_then(|outcome| decrypted(outcome, "password", &browser, read)),
                Err(problem) => Err(problem.clone()),
            },
        );
        read.passwords = found;
    }
    if wants(plan, "cookies") && !cancel.load(Ordering::Acquire) {
        let found = if_present(
            || has("cookies"),
            || match key {
                Ok(key) => chromium_secrets::cookies(path, key, now, cancel)
                    .and_then(|outcome| decrypted(outcome, "cookie", &browser, read)),
                Err(problem) => Err(problem.clone()),
            },
        );
        read.cookies = found;
    }
}

pub(super) fn read_autofill(
    plan: &ImportPlan,
    profile: &Path,
    key: Option<&crate::import_readers::chromium_secrets::Key>,
    cancel: &AtomicBool,
    read: &mut ReadProfile,
) {
    use crate::import_readers::chromium_autofill;
    let Some(found) = if_present(
        || crate::import::chromium_reads(profile, "autofill"),
        || chromium_autofill::load(profile, key, cancel),
    ) else {
        return;
    };
    let found = match found {
        Ok(outcome) => {
            if outcome.locked_cards > 0 {
                read.notes.push(format!(
                    "Unlock {} to import {}.",
                    plan.source_name,
                    plural(outcome.locked_cards, "saved card")
                ));
            }
            if outcome.undecryptable > 0 {
                read.secrets_left += 1;
                read.notes.push(format!(
                    "{} couldn't be decrypted.",
                    plural(outcome.undecryptable, "card")
                ));
            }
            if outcome.addresses.len() >= chromium_autofill::MAX_ADDRESSES
                || outcome.cards.len() >= chromium_autofill::MAX_CARDS
            {
                ardia_telemetry::counts::count("import_autofill_capped");
            }
            ardia_telemetry::counts::add("import_cards_locked", outcome.locked_cards as u64);
            ardia_telemetry::counts::add(
                "import_cards_undecryptable",
                outcome.undecryptable as u64,
            );
            Ok((outcome.addresses, outcome.cards))
        }
        Err(problem) if problem == chromium_autofill::NO_AUTOFILL => Ok((Vec::new(), Vec::new())),
        Err(problem) => Err(problem),
    };
    read.autofill = Some(found);
}

pub(super) fn read_chromium(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    cancel: &AtomicBool,
    tabs_key: Option<&crate::import_readers::chromium_sessions::SessionKey>,
    asks: bool,
) -> ReadProfile {
    let path = PathBuf::from(&profile.path);
    let has = |kind: &str| crate::import::chromium_reads(&path, kind);
    let mut read = ReadProfile {
        name: profile.name.clone(),
        default_profile: profile.is_default,
        ..ReadProfile::default()
    };
    let reads_file = reads_sidebar_file(plan, profile, asks);
    let app_kinds = from_app(plan, asks);
    let locked_tabs = plan.without_key && profile.tabs_need_key;
    if wants(plan, "tabs")
        && family(plan) == Family::Chromium
        && !reads_file
        && !app_kinds.contains(&"tabs")
        && !locked_tabs
    {
        read.tabs = if_present(
            || has("tabs"),
            || {
                crate::import_readers::chromium_sessions::load(&path, tabs_key).map(|session| {
                    read.tab_groups = session.groups;
                    session.tabs
                })
            },
        );
    }
    if dia_source(plan, asks) {
        read.dia.source = true;
        if profile.dia_sidebar && !reads_file && wants(plan, "favorites") {
            read.refused.push("favorites");
            read.notes.push(FAVORITES_LOCKED.to_owned());
        }
    }
    if reads_file {
        platform::read_dia_sidebar(plan, profile, tabs_key, asks, &app_kinds, &mut read);
    }
    read.dia.apple_script = !app_kinds.is_empty() && (!reads_file || read.dia.unreadable);
    if wants(plan, "bookmarks") {
        read.bookmarks = if_present(
            || has("bookmarks"),
            || {
                read_source(&ImportSource::ChromiumProfile {
                    label: plan.source_name.clone(),
                    path: path.clone(),
                })
            },
        );
    }
    if cancel.load(Ordering::Acquire) {
        return read;
    }
    if wants(plan, "history") {
        read.history = if_present(
            || has("history"),
            || crate::import_readers::chromium_history::read_cancellable(&path, cancel),
        );
    }
    if cancel.load(Ordering::Acquire) {
        return read;
    }
    if wants(plan, "extensions") {
        read.extensions = Some(extensions::list(&path));
    }
    read
}
