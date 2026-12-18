pub use ardia_webkit::logins::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ardia_engine::{PasswordPrompt, PasswordPromptAction};
use ardia_state::TabId;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::dropdown::Row;
use super::services::{self, PageMessage, js_string, later, url_origin};
use super::suggestions;
use crate::coordinator::AppCoordinator;

pub const LISTING_LIFETIME: Duration = Duration::from_secs(30);
pub const LANDING: Duration = Duration::from_secs(15);
pub const NAVIGATION_GRACE: Duration = Duration::from_millis(400);
pub const LANDING_CHECK: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
struct Pending {
    url: String,
    origin: String,
    username: String,
    password: Zeroizing<String>,
    update: bool,
    field: Value,
    usernames: Vec<String>,
}

#[derive(Clone, Debug)]
struct Field {
    tab: TabId,
    origin: String,
    url: String,
}

#[derive(Default)]
struct Book {
    listings: HashMap<String, (Instant, Vec<Login>)>,
    field: Option<Field>,
    shown: HashMap<String, Login>,
    ticket: u64,
    pending: HashMap<TabId, Pending>,
    landings: HashMap<TabId, u64>,
    turns: u64,
    never: HashSet<String>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    let mut slot = BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    run(slot.get_or_insert_with(Book::default))
}

fn number(data: &Value, key: &str) -> f64 {
    data.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

impl AppCoordinator {
    pub(super) fn webkit_page_origin(&self, tab: &TabId) -> Option<String> {
        services::page_url(tab).and_then(|url| url_origin(&url))
    }

    pub(super) fn webkit_profile_dir(&self, tab: &TabId) -> Option<String> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        self.service_profile_dir(&listed.profile_id)
    }

    fn webkit_passwords_offered(&self, tab: &TabId) -> bool {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if listed.is_incognito() || !self.ardia_offers_password_saving(tab) {
            return false;
        }
        self.engine_profile_flags(&listed.profile_id)
            .is_some_and(|flags| flags.passwords_offered)
    }

    pub(super) fn webkit_call(
        &self,
        tab: &TabId,
        name: &'static str,
        args: Value,
        done: impl FnOnce(&AppCoordinator, Value) + 'static,
    ) {
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_profile_dir(tab)) else {
            return;
        };
        let reply = engine.call_service(name, &dir, &args.to_string());
        let me = self.weak();
        self.spawn(async move {
            let value = reply
                .await
                .unwrap_or_else(|problem| json!({ "error": problem.to_string() }));
            if let Some(coordinator) = me.upgrade() {
                done(&coordinator, value);
            }
        });
    }

    pub(super) fn webkit_secret_call(
        &self,
        tab: &TabId,
        name: &'static str,
        args: Zeroizing<String>,
        done: impl FnOnce(&AppCoordinator, Value) + 'static,
    ) {
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_profile_dir(tab)) else {
            return;
        };
        let reply = engine.call_service_secret(name, &dir, args);
        let me = self.weak();
        self.spawn(async move {
            let value = match reply.await {
                Ok(secret) => secret.expose().clone(),
                Err(problem) => json!({ "error": problem.to_string() }),
            };
            if let Some(coordinator) = me.upgrade() {
                done(&coordinator, value);
            }
        });
    }

    pub(crate) fn webkit_login_field(&self, tab: &TabId, message: &PageMessage) {
        let data = &message.data;
        let claimed = data.get("origin").and_then(Value::as_str).map(normalized);
        let Some(origin) = message
            .origin
            .as_deref()
            .map(normalized)
            .filter(|o| Some(o) == claimed.as_ref())
        else {
            return self.webkit_close_logins(tab);
        };
        match data.get("event").and_then(Value::as_str).unwrap_or("show") {
            "show" | "input" => self.webkit_show_logins(tab, data, &origin),
            "key" => self.webkit_login_key(
                tab,
                data.get("key").and_then(Value::as_str).unwrap_or_default(),
            ),
            _ => self.webkit_close_logins(tab),
        }
    }

    fn webkit_show_logins(&self, tab: &TabId, data: &Value, origin: &str) {
        let page = self.webkit_page_origin(tab).map(|o| normalized(&o));
        let Some(url) = services::page_url(tab).filter(|_| page.as_deref() == Some(origin)) else {
            return self.webkit_close_logins(tab);
        };
        let password = data.get("password").and_then(Value::as_bool) == Some(true);
        let typed = if password {
            String::new()
        } else {
            data.get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let rect = (
            number(data, "x"),
            number(data, "y"),
            number(data, "width"),
            number(data, "height"),
        );
        let ticket = with_book(|book| {
            book.ticket += 1;
            book.field = Some(Field {
                tab: tab.clone(),
                origin: origin.to_owned(),
                url: url.clone(),
            });
            book.ticket
        });
        let key = format!("{tab}|{origin}");
        let cached = with_book(|book| {
            book.listings
                .get(&key)
                .filter(|(at, _)| at.elapsed() < LISTING_LIFETIME)
                .map(|(_, logins)| logins.clone())
        });
        let call_tab = tab.clone();
        let tab = tab.clone();
        let origin = origin.to_owned();
        let present = move |c: &AppCoordinator, logins: Vec<Login>| {
            let current = with_book(|book| {
                book.ticket == ticket && book.field.as_ref().is_some_and(|f| f.tab == tab)
            });
            if !current
                || c.webkit_page_origin(&tab)
                    .map(|o| normalized(&o))
                    .as_deref()
                    != Some(origin.as_str())
            {
                return;
            }
            c.webkit_present_logins(&tab, shown_logins(&logins, &typed), rect);
        };
        if let Some(logins) = cached {
            present(self, logins);
            return;
        }
        let listing = key;
        self.webkit_call(
            &call_tab,
            "ac_passwords_page_logins",
            json!({ "url": url }),
            move |c, reply| {
                let logins = logins_from(&reply);
                if reply.get("error").is_none() {
                    with_book(|book| {
                        book.listings
                            .insert(listing, (Instant::now(), logins.clone()));
                    });
                }
                present(c, logins);
            },
        );
    }

    fn webkit_present_logins(&self, tab: &TabId, logins: Vec<Login>, rect: (f64, f64, f64, f64)) {
        if logins.is_empty() {
            return self.webkit_close_logins(tab);
        }
        with_book(|book| {
            book.shown = logins.iter().map(|l| (row_id(l), l.clone())).collect();
        });
        let rows: Vec<Row> = logins.iter().map(row_of).collect();
        if suggestions::show(
            self,
            tab,
            rows,
            rect,
            |app, tab, row| app.webkit_login_picked(tab, &row.id),
            sync_logins_page,
            || with_book(|book| book.field = None),
        )
        .is_err()
        {
            self.webkit_close_logins(tab);
        }
    }

    fn webkit_login_key(&self, tab: &TabId, key: &str) {
        let ours = with_book(|book| book.field.as_ref().is_some_and(|f| &f.tab == tab));
        if ours {
            suggestions::key(
                key,
                |row| self.webkit_login_picked(tab, &row.id),
                || self.webkit_close_logins(tab),
            );
        }
    }

    pub(crate) fn webkit_close_logins(&self, tab: &TabId) {
        let ours = with_book(|book| {
            let ours = book.field.as_ref().is_none_or(|f| &f.tab == tab);
            if ours {
                book.ticket += 1;
                book.field = None;
                book.shown.clear();
            }
            ours
        });
        if !ours {
            return;
        }
        suggestions::close();
        sync_logins_page(tab);
    }

    fn webkit_login_picked(&self, tab: &TabId, id: &str) {
        let Some((field, login)) = with_book(|book| {
            let field = book.field.clone()?;
            let login = book.shown.get(id).cloned()?;
            Some((field, login))
        }) else {
            return;
        };
        self.webkit_close_logins(tab);
        let args = Zeroizing::new(
            json!({ "url": field.url, "realm": login.realm, "username": login.username })
                .to_string(),
        );
        let tab = tab.clone();
        self.webkit_secret_call(
            &tab.clone(),
            "ac_passwords_page_fill",
            args,
            move |c, reply| {
                if lacks_call(&reply) {
                    let args = Zeroizing::new(
                        json!({ "origin": field.origin, "username": login.username }).to_string(),
                    );
                    let username = login.username.clone();
                    let origin = field.origin.clone();
                    c.webkit_secret_call(
                        &tab.clone(),
                        "ac_passwords_reveal",
                        args,
                        move |c, reply| {
                            if let Some(password) = reply.get("password").and_then(Value::as_str) {
                                c.webkit_fill_login(&tab, &origin, &username, password);
                            }
                        },
                    );
                    return;
                }
                let Some(password) = reply.get("password").and_then(Value::as_str) else {
                    return;
                };
                let username = reply
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or(&login.username)
                    .to_owned();
                c.webkit_fill_login(&tab, &field.origin, &username, password);
            },
        );
    }

    fn webkit_fill_login(&self, tab: &TabId, origin: &str, username: &str, password: &str) {
        if self
            .webkit_page_origin(tab)
            .map(|o| normalized(&o))
            .as_deref()
            != Some(origin)
        {
            return;
        }
        let code = Zeroizing::new(format!(
            "window.__ardiaLogins ? window.__ardiaLogins.fill({}, {}, {}) : false",
            js_string(username),
            js_string(password),
            js_string(origin)
        ));
        services::run(tab, None, &code, None);
        self.webkit_service_count("autofillFill");
    }
}

mod save;

fn sync_logins_page(tab: &TabId) {
    let (open, picking) = suggestions::state();
    let code = format!("window.__ardiaLogins && window.__ardiaLogins.dropdown({open}, {picking})");
    services::run(tab, None, &code, None);
}

#[cfg(test)]
mod tests;
