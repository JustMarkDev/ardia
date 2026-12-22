use super::*;

impl AppCoordinator {
    pub(crate) fn webkit_login_submitted(&self, tab: &TabId, message: &PageMessage) {
        let data = &message.data;
        let claimed = data.get("origin").and_then(Value::as_str).map(normalized);
        let Some(origin) = message
            .origin
            .as_deref()
            .map(normalized)
            .filter(|o| Some(o) == claimed.as_ref())
        else {
            return;
        };
        if !self.webkit_passwords_offered(tab) {
            return;
        }
        let Some(password) = data
            .get("password")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(|p| Zeroizing::new(p.to_owned()))
        else {
            return;
        };
        if !(origin.starts_with("https://") || origin.starts_with("http://"))
            || with_book(|book| book.never.contains(&origin))
        {
            return;
        }
        let username = data
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let field = submitted_field(data.get("field"));
        let url = if self
            .webkit_page_origin(tab)
            .map(|o| normalized(&o))
            .as_deref()
            == Some(origin.as_str())
        {
            services::page_url(tab).unwrap_or_else(|| format!("{origin}/"))
        } else {
            format!("{origin}/")
        };
        let args = Zeroizing::new(
            json!({ "url": url, "username": username, "password": password.as_str() }).to_string(),
        );
        let tab = tab.clone();
        self.webkit_secret_call(
            &tab.clone(),
            "ac_passwords_page_submitted",
            args,
            move |c, reply| {
                let state = reply
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let pending = |update: bool, username: String, usernames: Vec<String>| Pending {
                    url: url.clone(),
                    origin: origin.clone(),
                    username,
                    password: password.clone(),
                    update,
                    field: field.clone(),
                    usernames,
                };
                match state {
                    "save" => c.webkit_offer_save(
                        &tab,
                        pending(false, username.clone(), vec![username.clone()]),
                    ),
                    "update" => {
                        let saved = reply
                            .get("username")
                            .and_then(Value::as_str)
                            .unwrap_or(&username)
                            .to_owned();
                        let usernames = reply
                            .get("usernames")
                            .and_then(Value::as_array)
                            .map(|list| {
                                list.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_else(|| vec![saved.clone()]);
                        c.webkit_offer_save(&tab, pending(true, saved, usernames));
                    }
                    _ => {}
                }
            },
        );
    }

    fn webkit_offer_save(&self, tab: &TabId, pending: Pending) {
        let turn = with_book(|book| {
            book.turns += 1;
            book.pending.insert(tab.clone(), pending);
            book.landings.insert(tab.clone(), book.turns);
            book.turns
        });
        let deadline = Instant::now() + LANDING;
        let tab = tab.clone();
        later(self, NAVIGATION_GRACE, move |c| {
            c.webkit_land_save(&tab, turn, deadline)
        });
    }

    fn webkit_land_save(&self, tab: &TabId, turn: u64, deadline: Instant) {
        if with_book(|book| book.landings.get(tab) != Some(&turn)) {
            return;
        }
        let Some(pending) = with_book(|book| book.pending.get(tab).cloned()) else {
            with_book(|book| book.landings.remove(tab));
            return;
        };
        if !crate::webkit::page::has(tab) {
            with_book(|book| book.landings.remove(tab));
            return;
        }
        let last = Instant::now() >= deadline;
        if services::page_loading(tab) && !last {
            let tab = tab.clone();
            later(self, LANDING_CHECK, move |c| {
                c.webkit_land_save(&tab, turn, deadline)
            });
            return;
        }
        let code = format!(
            "window.__ardiaLogins ? window.__ardiaLogins.formShown({}, {}) : false",
            js_string(&pending.origin),
            pending.field
        );
        let me = self.weak();
        let tab = tab.clone();
        services::run(
            &tab.clone(),
            None,
            &code,
            Some(Box::new(move |shown| {
                let Some(c) = me.upgrade() else {
                    return;
                };
                c.webkit_finish_land_save(&tab, turn, deadline, last, &pending, shown.as_ref());
            })),
        );
    }

    pub(super) fn webkit_finish_land_save(
        &self,
        tab: &TabId,
        turn: u64,
        deadline: Instant,
        last: bool,
        pending: &Pending,
        shown: Option<&Value>,
    ) {
        if with_book(|book| book.landings.get(tab) != Some(&turn)) {
            return;
        }
        if !form_shown_answer(shown) {
            with_book(|book| book.landings.remove(tab));
            self.webkit_service_count(if pending.update {
                "autofillUpdateOffer"
            } else {
                "autofillSaveOffer"
            });
            self.webkit_raise_password_prompt(tab, pending);
            return;
        }
        if !last {
            let tab = tab.clone();
            later(self, LANDING_CHECK, move |c| {
                c.webkit_land_save(&tab, turn, deadline)
            });
            return;
        }
        with_book(|book| {
            book.landings.remove(tab);
            book.pending.remove(tab);
        });
        self.webkit_service_count("autofillSaveSuppressed");
    }

    fn webkit_raise_password_prompt(&self, tab: &TabId, pending: &Pending) {
        if !self.ardia_offers_password_saving(tab) {
            with_book(|book| book.pending.remove(tab));
            if self.bridge.lock().prompts.clear_password(tab) {
                self.publish_prompts(tab);
            }
            ardia_telemetry::counts::count(
                crate::events_pump::PASSWORD_PROMPTS_LEFT_TO_OTHER_MANAGERS,
            );
            return;
        }
        let prompt = PasswordPrompt {
            state: if pending.update { "update" } else { "save" }.into(),
            origin: pending.origin.clone(),
            username: pending.username.clone(),
            usernames: pending.usernames.clone(),
            password_length: Some(pending.password.chars().count() as u32),
            federation: Some(String::new()),
            extra: Default::default(),
        };
        let changed = self.bridge.lock().prompts.password(tab, &prompt);
        if changed {
            self.publish_prompts(tab);
        }
    }

    pub(crate) fn webkit_resolve_password(
        &self,
        tab: &TabId,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> bool {
        if !crate::webkit::page::has(tab) {
            return false;
        }
        let Some(login) = with_book(|book| book.pending.remove(tab)) else {
            return true;
        };
        let name = username
            .map(str::to_owned)
            .unwrap_or(login.username.clone());
        let secret = Zeroizing::new(
            password
                .map(str::to_owned)
                .unwrap_or_else(|| login.password.to_string()),
        );
        with_book(|book| {
            book.listings.remove(&format!("{tab}|{}", login.origin));
        });
        match action {
            PasswordPromptAction::Save => {
                let args = Zeroizing::new(
                    json!({ "origin": login.origin, "username": name, "password": secret.as_str() })
                        .to_string(),
                );
                self.webkit_secret_call(tab, "ac_passwords_add", args, |c, reply| {
                    if reply.get("error").is_none() {
                        c.webkit_service_count("autofillSave");
                    }
                });
            }
            PasswordPromptAction::Update if login.update => {
                let args = Zeroizing::new(
                    json!({ "url": login.url, "username": name, "password": secret.as_str() })
                        .to_string(),
                );
                let tab_again = tab.clone();
                let origin = login.origin;
                self.webkit_secret_call(tab, "ac_passwords_page_update", args, move |c, reply| {
                    if reply.get("error").is_none() {
                        return c.webkit_service_count("autofillUpdate");
                    }
                    if !lacks_call(&reply) {
                        return;
                    }
                    let args = Zeroizing::new(
                        json!({
                            "origin": origin,
                            "username": name,
                            "newPassword": secret.as_str()
                        })
                        .to_string(),
                    );
                    c.webkit_secret_call(&tab_again, "ac_passwords_update", args, |c, reply| {
                        if reply.get("error").is_none() {
                            c.webkit_service_count("autofillUpdate");
                        }
                    });
                });
            }
            PasswordPromptAction::Never => {
                self.webkit_service_count("autofillNever");
                let origin = login.origin.clone();
                self.webkit_call(
                    tab,
                    "ac_passwords_page_never",
                    json!({ "url": login.url }),
                    move |_, reply| {
                        if lacks_call(&reply) {
                            with_book(|book| book.never.insert(origin));
                        }
                    },
                );
            }
            PasswordPromptAction::Update
            | PasswordPromptAction::Nope
            | PasswordPromptAction::Dismiss => {}
        }
        true
    }

    pub(crate) fn webkit_logins_committed(&self, tab: &TabId) {
        let ours = with_book(|book| book.field.as_ref().is_some_and(|f| &f.tab == tab));
        if ours {
            self.webkit_close_logins(tab);
        }
    }

    pub(crate) fn webkit_logins_closed(&self, tab: &TabId) {
        with_book(|book| {
            book.pending.remove(tab);
            book.landings.remove(tab);
        });
        self.webkit_close_logins(tab);
        self.webkit_close_autofill(tab);
    }

    pub(crate) fn webkit_service_count(&self, name: &str) {
        crate::webkit::telemetry::note_webkit_count(name);
    }
}

pub(super) fn form_shown_answer(shown: Option<&Value>) -> bool {
    shown.is_some_and(|value| {
        value
            .as_bool()
            .unwrap_or_else(|| value.as_f64().is_some_and(|v| v != 0.0))
    })
}
