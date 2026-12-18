use super::*;

impl AppCoordinator {
    pub(super) fn webkit_autofill_submitted(
        &self,
        tab: &TabId,
        token: &str,
        origin: &str,
        data: &Value,
    ) {
        let state = self.store().snapshot();
        if state.tab(tab.as_str()).is_none_or(|t| t.is_incognito()) {
            return;
        }
        let Some(toggles) = self.webkit_toggles(tab) else {
            return;
        };
        let address = toggles
            .addresses_autofilled
            .then(|| data.get("address"))
            .flatten()
            .and_then(|raw| importable_address(raw, &region));
        let secure = suggestions::frame_secure(tab, &format!("autofill:{token}"));
        let (year, month) = now_year_month();
        let card = toggles
            .cards_autofilled
            .then_some(())
            .filter(|_| secure)
            .and_then(|_| data.get("card"))
            .and_then(|card| importable_card(card, year, month));
        match card {
            Some(card) => self.webkit_offer_card(tab, origin, card, address),
            None => {
                if let Some(address) = address {
                    self.webkit_offer_address(tab, origin, address);
                }
            }
        }
    }

    fn webkit_offer_card(
        &self,
        tab: &TabId,
        origin: &str,
        card: (String, String, i64, i64),
        address: Option<Map<String, Value>>,
    ) {
        let (number, name, month, year) = card;
        let network = network_of(&number);
        let last4: String = number
            .chars()
            .skip(number.chars().count().saturating_sub(4))
            .collect();
        let strike_key = format!("card|{network}|{last4}");
        if with_book(|book| book.strikes.get(&strike_key).copied().unwrap_or(0)) >= MAX_STRIKES {
            if let Some(address) = address {
                self.webkit_offer_address(tab, origin, address);
            }
            return;
        }
        let tab = tab.clone();
        let origin = origin.to_owned();
        let number = Zeroizing::new(number);
        self.webkit_call(
            &tab.clone(),
            "ac_autofill_cards",
            json!({}),
            move |c, reply| {
                let saved = reply
                    .get("cards")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if saved
                    .iter()
                    .any(|s| text(s, "last4") == last4 && text(s, "network") == network)
                {
                    if let Some(address) = address {
                        c.webkit_offer_address(&tab, &origin, address);
                    }
                    return;
                }
                let identifier = format!(
                    "{} • {}",
                    card_label(network, &last4),
                    expiry_label(month, year)
                );
                let payload = json!({
                    "kind": "saveCard",
                    "title": "Save card?",
                    "message": "To pay faster next time, save your card to your device",
                    "accept": "Save",
                    "decline": "No Thanks",
                    "footer": "",
                    "lines": [identifier],
                });
                let fields = json!({ "name": name, "expMonth": month, "expYear": year });
                c.webkit_enqueue_offer(
                    &tab,
                    "card",
                    payload,
                    &origin,
                    strike_key,
                    Save::Card { fields, number },
                );
            },
        );
    }

    fn webkit_offer_address(&self, tab: &TabId, origin: &str, address: Map<String, Value>) {
        let strike_key = format!("address|{origin}");
        if with_book(|book| book.strikes.get(&strike_key).copied().unwrap_or(0)) >= MAX_STRIKES {
            return;
        }
        let tab = tab.clone();
        let origin = origin.to_owned();
        self.webkit_call(
            &tab.clone(),
            "ac_autofill_addresses",
            json!({}),
            move |c, reply| {
                let saved = reply
                    .get("addresses")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some((kind, payload, fields)) = address_offer(&saved, &address) {
                    c.webkit_enqueue_offer(
                        &tab,
                        kind,
                        payload,
                        &origin,
                        strike_key,
                        Save::Address(fields),
                    );
                }
            },
        );
    }

    fn webkit_enqueue_offer(
        &self,
        tab: &TabId,
        kind: &str,
        payload: Value,
        origin: &str,
        strike_key: String,
        save: Save,
    ) {
        let closed = with_book(|book| {
            book.last_prompt += 1;
            let id = book.last_prompt;
            let mut full = payload;
            full["id"] = json!(id);
            full["origin"] = json!(origin);
            let offers = book.offers.entry(tab.clone()).or_default();
            offers.queue.retain(|o| o.kind != kind);
            let closed = offers
                .shown
                .take_if(|shown| shown.kind == kind)
                .map(|shown| shown.id);
            offers.queue.push(Offer {
                id,
                kind: kind.to_owned(),
                payload: full,
                strike_key,
                save,
            });
            closed
        });
        if let Some(id) = closed {
            self.webkit_close_autofill_prompt(tab, id);
        }
        self.webkit_show_next_offer(tab);
    }

    fn webkit_close_autofill_prompt(&self, tab: &TabId, id: i64) {
        if self.bridge.lock().prompts.clear_autofill(tab, Some(id)) {
            self.publish_prompts(tab);
        }
    }

    fn webkit_show_next_offer(&self, tab: &TabId) {
        let next = with_book(|book| {
            let offers = book.offers.get_mut(tab)?;
            if offers.shown.is_some() || offers.queue.is_empty() {
                return None;
            }
            let offer = offers.queue.remove(0);
            offers.shown = Some(offer.clone());
            Some(offer)
        });
        let Some(offer) = next else {
            return;
        };
        self.webkit_service_count(if offer.kind == "card" {
            "autofillCardSaveOffer"
        } else {
            "autofillAddressSaveOffer"
        });
        let Ok(prompt) = serde_json::from_value::<AutofillPrompt>(offer.payload) else {
            return;
        };
        if self.bridge.lock().prompts.autofill(tab, &prompt) {
            self.publish_prompts(tab);
        }
    }

    pub(crate) fn webkit_resolve_autofill(
        &self,
        tab: &TabId,
        prompt_id: i64,
        action: AutofillPromptAction,
    ) -> bool {
        if !crate::webkit::page::has(tab) {
            return false;
        }
        let offer = with_book(|book| {
            let offers = book.offers.get_mut(tab)?;
            offers.shown.take_if(|shown| shown.id == prompt_id)
        });
        let Some(offer) = offer else {
            return true;
        };
        match action {
            AutofillPromptAction::Accept => {
                with_book(|book| book.strikes.remove(&offer.strike_key));
                let counted = if offer.kind == "card" {
                    "autofillCardSave"
                } else {
                    "autofillAddressSave"
                };
                match offer.save {
                    Save::Card { fields, number } => {
                        let args = Zeroizing::new(
                            json!({ "card": fields, "number": number.as_str() }).to_string(),
                        );
                        self.webkit_secret_call(
                            tab,
                            "ac_autofill_save_card",
                            args,
                            move |c, reply| {
                                if reply.get("error").is_none() {
                                    c.webkit_service_count(counted);
                                }
                            },
                        );
                    }
                    Save::Address(fields) => {
                        let fields: Map<String, Value> = fields
                            .as_object()
                            .map(|o| {
                                o.iter()
                                    .filter_map(|(k, v)| match v {
                                        Value::String(s) => {
                                            Some((k.clone(), Value::String(s.clone())))
                                        }
                                        Value::Number(n) => {
                                            Some((k.clone(), Value::String(n.to_string())))
                                        }
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.webkit_call(
                            tab,
                            "ac_autofill_save_address",
                            json!({ "address": fields }),
                            move |c, reply| {
                                if reply.get("error").is_none() {
                                    c.webkit_service_count(counted);
                                }
                            },
                        );
                    }
                }
            }
            AutofillPromptAction::Decline => {
                with_book(|book| *book.strikes.entry(offer.strike_key.clone()).or_default() += 1)
            }
            AutofillPromptAction::Dismiss => {}
        }
        self.webkit_close_autofill_prompt(tab, prompt_id);
        self.webkit_show_next_offer(tab);
        true
    }
}
