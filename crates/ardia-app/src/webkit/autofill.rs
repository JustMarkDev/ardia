pub use ardia_webkit::autofill::*;
use std::collections::HashMap;
use std::sync::Mutex;

use ardia_engine::{AutofillPrompt, AutofillPromptAction};
use ardia_state::TabId;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::dropdown::Row;
use super::services::{self, PageMessage, js_string};
use super::suggestions;
use crate::coordinator::AppCoordinator;

#[derive(Clone, Debug)]
struct Target {
    tab: TabId,
    frame: String,
    origin: String,
    token: String,
    kind: Kind,
    kind_type: String,
    typed: String,
    needs_number: bool,
}

#[derive(Clone, Debug)]
enum Save {
    Card {
        fields: Value,
        number: Zeroizing<String>,
    },
    Address(Value),
}

#[derive(Clone, Debug)]
struct Offer {
    id: i64,
    kind: String,
    payload: Value,
    strike_key: String,
    save: Save,
}

#[derive(Default)]
struct Offers {
    queue: std::collections::VecDeque<Offer>,
    shown: Option<Offer>,
}

#[derive(Default)]
struct Book {
    target: Option<Target>,
    entries: Vec<Value>,
    entries_token: String,
    ticket: u64,
    offers: HashMap<TabId, Offers>,
    strikes: HashMap<String, u32>,
    last_prompt: i64,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    let mut slot = BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    run(slot.get_or_insert_with(|| Book {
        last_prompt: FIRST_PROMPT_ID,
        ..Book::default()
    }))
}

impl AppCoordinator {
    fn webkit_toggles(&self, tab: &TabId) -> Option<ardia_ui::ProfileFlags> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        self.engine_profile_flags(&listed.profile_id)
    }

    pub(crate) fn webkit_autofill_message(&self, tab: &TabId, message: &PageMessage) {
        let data = &message.data;
        let Some(token) = data
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let page = self.webkit_page_origin(tab);
        let Some(origin) = message.origin.clone().filter(|o| Some(o) == page.as_ref()) else {
            let same = with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
            if same {
                self.webkit_close_autofill(tab);
            }
            return;
        };
        match message.kind.as_str() {
            "field" => match data.get("event").and_then(Value::as_str).unwrap_or("show") {
                "show" | "input" => self.webkit_autofill_show(tab, token, &origin, data),
                "key" => {
                    let same =
                        with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
                    if same {
                        self.webkit_autofill_key(
                            tab,
                            data.get("key").and_then(Value::as_str).unwrap_or_default(),
                        );
                    }
                }
                _ => {
                    let same =
                        with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
                    if same {
                        self.webkit_close_autofill(tab);
                    }
                }
            },
            "submit" => self.webkit_autofill_submitted(tab, token, &origin, data),
            _ => {}
        }
    }

    fn webkit_autofill_show(&self, tab: &TabId, token: &str, origin: &str, data: &Value) {
        let Some(toggles) = self.webkit_toggles(tab) else {
            return self.webkit_close_autofill(tab);
        };
        let Some(kind) = data
            .get("kind")
            .and_then(Value::as_str)
            .and_then(Kind::parse)
        else {
            return self.webkit_close_autofill(tab);
        };
        let fills = match kind {
            Kind::Address => toggles.addresses_autofilled,
            Kind::Card => toggles.cards_autofilled,
        };
        let Some(kind_type) = data.get("type").and_then(Value::as_str).filter(|_| fills) else {
            return self.webkit_close_autofill(tab);
        };
        let rect = (
            data.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("width").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("height").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let frame = format!("autofill:{token}");
        let target = Target {
            tab: tab.clone(),
            frame: frame.clone(),
            origin: origin.to_owned(),
            token: token.to_owned(),
            kind,
            kind_type: kind_type.to_owned(),
            typed: data
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect(),
            needs_number: data.get("needsNumber").and_then(Value::as_bool) == Some(true),
        };
        let input = data.get("event").and_then(Value::as_str) == Some("input");
        let (reuse, ticket) = with_book(|book| {
            let reuse = input
                && book
                    .target
                    .as_ref()
                    .is_some_and(|t| t.token == token && t.kind == kind)
                && book.entries_token == token;
            book.target = Some(target.clone());
            book.ticket += 1;
            (reuse, book.ticket)
        });
        if kind == Kind::Card && !suggestions::frame_secure(tab, &frame) {
            let mut notice = Row::new("", INSECURE_NOTICE, "", "lock.slash");
            notice.enabled = false;
            return self.webkit_autofill_present(tab, vec![notice], rect);
        }
        if reuse {
            let rows = with_book(|book| {
                rows_for(
                    &book.entries,
                    kind,
                    &target.kind_type,
                    &target.typed,
                    &country,
                )
            });
            return self.webkit_autofill_present(tab, rows, rect);
        }
        let service = match kind {
            Kind::Address => "ac_autofill_addresses",
            Kind::Card => "ac_autofill_cards",
        };
        let list_key = match kind {
            Kind::Address => "addresses",
            Kind::Card => "cards",
        };
        let tab = tab.clone();
        let origin = origin.to_owned();
        self.webkit_call(&tab.clone(), service, json!({}), move |c, reply| {
            let list = reply
                .get(list_key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let current = with_book(|book| {
                if book.ticket != ticket || book.target.as_ref().is_none_or(|t| t.tab != tab) {
                    return None;
                }
                book.entries = list;
                book.entries_token = target.token.clone();
                Some(rows_for(
                    &book.entries,
                    kind,
                    &target.kind_type,
                    &target.typed,
                    &country,
                ))
            });
            if c.webkit_page_origin(&tab).as_deref() != Some(origin.as_str()) {
                return;
            }
            if let Some(rows) = current {
                c.webkit_autofill_present(&tab, rows, rect);
            }
        });
    }

    fn webkit_autofill_present(&self, tab: &TabId, rows: Vec<Row>, rect: (f64, f64, f64, f64)) {
        if rows.is_empty() {
            return self.webkit_close_autofill(tab);
        }
        if suggestions::show(
            self,
            tab,
            rows,
            rect,
            Self::webkit_autofill_picked,
            sync_autofill_page,
            || with_book(|book| book.target = None),
        )
        .is_err()
        {
            self.webkit_close_autofill(tab);
        }
    }

    fn webkit_autofill_key(&self, tab: &TabId, key: &str) {
        suggestions::key(
            key,
            |row| self.webkit_autofill_picked(tab, row),
            || self.webkit_close_autofill(tab),
        );
    }

    pub(crate) fn webkit_close_autofill(&self, tab: &TabId) {
        let target = with_book(|book| {
            if book.target.as_ref().is_some_and(|t| &t.tab == tab) {
                book.ticket += 1;
                book.target.take()
            } else {
                None
            }
        });
        let Some(target) = target else {
            return;
        };
        suggestions::close();
        sync_target(&target, false, false);
    }

    fn webkit_autofill_picked(&self, tab: &TabId, row: Row) {
        if !row.enabled {
            return;
        }
        let Some(target) = with_book(|book| book.target.clone()).filter(|t| &t.tab == tab) else {
            return;
        };
        if row.id == MANAGE_ROW {
            self.webkit_close_autofill(tab);
            let state = self.store().snapshot();
            if let Some(listed) = state.tab(tab.as_str()) {
                let destination = match target.kind {
                    Kind::Address => ardia_ui::settings::SettingsDestination::addresses(
                        listed.profile_id.clone(),
                    ),
                    Kind::Card => {
                        ardia_ui::settings::SettingsDestination::cards(listed.profile_id.clone())
                    }
                };
                self.effect(crate::coordinator::ShellEffect::open_settings(Some(
                    destination,
                )));
            }
            return;
        }
        let Some(entry) = with_book(|book| {
            book.entries
                .iter()
                .find(|e| e.get("id").and_then(Value::as_str) == Some(row.id.as_str()))
                .cloned()
        }) else {
            return;
        };
        self.webkit_close_autofill(tab);
        match target.kind {
            Kind::Address => {
                let mut values = Map::new();
                for key in ADDRESS_KEYS {
                    values.insert(key.into(), Value::String(text(&entry, key)));
                }
                values.insert(
                    "countryName".into(),
                    Value::String(country(&text(&entry, "country"))),
                );
                self.webkit_autofill_fill(
                    &target,
                    "address",
                    Value::Object(values),
                    "autofillAddressFill",
                );
            }
            Kind::Card => {
                let values = json!({
                    "name": text(&entry, "name"),
                    "network": text(&entry, "network"),
                    "expMonth": entry.get("expMonth").cloned().unwrap_or(Value::Null),
                    "expYear": entry.get("expYear").cloned().unwrap_or(Value::Null),
                });
                if !target.needs_number {
                    return self.webkit_autofill_fill(&target, "card", values, "autofillCardFill");
                }
                let args = Zeroizing::new(json!({ "id": row.id }).to_string());
                self.webkit_secret_call(
                    &target.tab.clone(),
                    "ac_autofill_card_number",
                    args,
                    move |c, reply| {
                        let Some(number) = reply
                            .get("number")
                            .and_then(Value::as_str)
                            .filter(|n| !n.is_empty())
                        else {
                            return c.webkit_service_count("autofillCardReauthRefused");
                        };
                        let mut values = values;
                        values["number"] = Value::String(number.to_owned());
                        c.webkit_autofill_fill(&target, "card", values, "autofillCardFill");
                    },
                );
            }
        }
    }

    fn webkit_autofill_fill(
        &self,
        target: &Target,
        kind: &str,
        values: Value,
        counted: &'static str,
    ) {
        if self.webkit_page_origin(&target.tab).as_deref() != Some(target.origin.as_str()) {
            return;
        }
        let code = Zeroizing::new(format!(
            "window.__ardiaAutofill ? window.__ardiaAutofill.fill({}, {}, {}) : 0",
            js_string(&target.token),
            js_string(kind),
            values
        ));
        let me = self.weak();
        services::run(
            &target.tab,
            Some(&target.frame),
            &code,
            Some(Box::new(move |result| {
                if result.as_ref().and_then(Value::as_f64).unwrap_or(0.0) > 0.0
                    && let Some(c) = me.upgrade()
                {
                    c.webkit_service_count(counted);
                }
            })),
        );
    }
}

mod save;

fn sync_target(target: &Target, open: bool, picking: bool) {
    let code = format!(
        "window.__ardiaAutofill && window.__ardiaAutofill.dropdown({}, {open}, {picking})",
        js_string(&target.token)
    );
    services::run(&target.tab, Some(&target.frame), &code, None);
}

fn sync_autofill_page(tab: &TabId) {
    let Some(target) = with_book(|book| book.target.clone()).filter(|t| &t.tab == tab) else {
        return;
    };
    let (open, picking) = suggestions::state();
    sync_target(&target, open, picking);
}
