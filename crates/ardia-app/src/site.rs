mod changes;

use std::collections::HashMap;
use std::sync::Arc;

use ardia_engine::{
    DeviceChooser, DevicePickerAction, EngineEvent, EngineTabId, PermissionResult, SecurityInfo,
    SecurityLevel, Services,
};
use ardia_state::TabId;
use ardia_state::windows::Popover;
use ardia_ui::host_data::HostTopics;
use ardia_ui::site::model::{
    self, AutofillAsk, AutofillChange, BlockedPopupItem, CertificateView, DeviceAsk,
    DeviceOptionView, ExternalAppAsk, PageSelection, PasswordAsk, PermissionAsk, PopupsAnswer,
    SecurityView, SelectionRect, SettingValue, SiteSettings,
};
use ardia_ui::site::{SiteAnswer, SitePage, SitePanel};
use ardia_ui::{Confirmation, HostCommand, UiHost as _};
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::prompts::{PromptEntry, RequestKind};

pub const SELECTION_FOR_FIND_SCRIPT: &str = "post(\"result\", JSON.stringify((() => { const field = document.activeElement; const tag = field && field.tagName; if (tag === 'INPUT' && field.type === 'password') return ''; if ((tag === 'INPUT' || tag === 'TEXTAREA') && typeof field.selectionStart === 'number') return String(field.value || '').slice(field.selectionStart, field.selectionEnd).trim().slice(0, 500); return String(getSelection() || '').trim().slice(0, 500); })()))";

#[derive(Default)]
pub struct SiteBook {
    panels: HashMap<TabId, PagePanel>,
    selections: HashMap<TabId, PageSelection>,
    auto_pip_turn_on: u64,
}

#[derive(Default)]
struct PagePanel {
    origin: Option<String>,
    panel: SitePanel,
}

pub(crate) fn site_clear_note(outcome: Option<&Value>) -> (String, bool) {
    let cookies = outcome.and_then(|value| value.get("cookies").and_then(Value::as_u64));
    let storage = outcome
        .and_then(|value| value.get("storage").and_then(Value::as_bool))
        .unwrap_or(false);
    match (cookies, storage) {
        (Some(count), true) if count > 0 => (
            format!(
                "Cleared {count} cookie{} and site data",
                if count == 1 { "" } else { "s" }
            ),
            true,
        ),
        (_, true) => ("Cleared site data".to_owned(), true),
        (Some(count), false) if count > 0 => (
            format!(
                "Cleared {count} cookie{}, but some site data couldn't be cleared",
                if count == 1 { "" } else { "s" }
            ),
            false,
        ),
        _ => ("Some site data couldn't be cleared".to_owned(), false),
    }
}

impl SiteBook {
    pub fn forget_tab(&mut self, tab: &TabId) {
        self.panels.remove(tab);
        self.selections.remove(tab);
    }

    pub fn keep_tabs(&mut self, open: impl Fn(&TabId) -> bool) {
        self.panels.retain(|tab, _| open(tab));
        self.selections.retain(|tab, _| open(tab));
    }

    pub fn tab_count(&self) -> usize {
        self.panels.len() + self.selections.len()
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(on)) => *on,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        _ => false,
    }
}

fn optional_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub fn image_from_data_url(url: &str) -> Option<Arc<gpui::Image>> {
    let bytes = crate::favicons::data_url_bytes(url)?;
    let format = image::guess_format(&bytes).ok()?;
    let format = match format {
        image::ImageFormat::Png => gpui::ImageFormat::Png,
        image::ImageFormat::Jpeg => gpui::ImageFormat::Jpeg,
        image::ImageFormat::Gif => gpui::ImageFormat::Gif,
        image::ImageFormat::WebP => gpui::ImageFormat::Webp,
        image::ImageFormat::Bmp => gpui::ImageFormat::Bmp,
        _ => return None,
    };
    Some(Arc::new(gpui::Image::from_bytes(format, bytes)))
}

pub fn external_app_ask(request: &Value) -> Option<ExternalAppAsk> {
    let id = optional_text(request, "id")?;
    optional_text(request, "app")?;
    Some(ExternalAppAsk {
        id,
        title: text(request, "title"),
        message: optional_text(request, "message"),
        icon: optional_text(request, "icon").and_then(|icon| image_from_data_url(&icon)),
        remember: optional_text(request, "remember"),
    })
}

pub const EXTERNAL_APP_ICON_POINTS: f32 = 32.0;

pub(crate) struct SitePageSources {
    entries: Vec<PromptEntry>,
    popups: Vec<ardia_engine::BlockedPopup>,
    device: Option<DeviceAsk>,
    engine_offer: Option<crate::webkit::tabs::EngineOffer>,
}

impl SitePageSources {
    pub(crate) fn read(bridge: &crate::coordinator::Bridge, tab: &TabId) -> SitePageSources {
        let device = bridge.tabs.by_left(tab).and_then(|page| {
            bridge.prompts.held().rev().find_map(|event| match event {
                EngineEvent::DeviceChooser {
                    tab: Some(owner),
                    chooser,
                } if owner == page && chooser.open => Some(device_ask(chooser)),
                _ => None,
            })
        });
        SitePageSources {
            entries: bridge.prompts.entries(tab).to_vec(),
            popups: bridge.prompts.blocked_popups(tab),
            device,
            engine_offer: bridge.webkit.offers.get(tab).cloned(),
        }
    }

    pub(crate) fn page(
        self,
        mut app_icon: impl FnMut(&str) -> Option<Arc<gpui::Image>>,
    ) -> SitePage {
        let mut page = SitePage::default();
        for entry in self.entries {
            match entry {
                PromptEntry::Permission {
                    request_id,
                    origin,
                    permissions,
                    ..
                } if page.permission.is_none() => {
                    page.permission = Some(PermissionAsk {
                        id: request_id,
                        origin,
                        permissions,
                    })
                }
                PromptEntry::ExternalApp { request, .. } => {
                    page.external_app = external_app_ask_with_icon(&request, |path| app_icon(path))
                }
                PromptEntry::Password { prompt, .. } => page.password = Some(password_ask(&prompt)),
                PromptEntry::Autofill { prompt, .. } => page.autofill = Some(autofill_ask(&prompt)),
                PromptEntry::Permission { .. } => {}
            }
        }
        page.device = self.device;
        page.engine_offer = self
            .engine_offer
            .map(|offer| ardia_ui::site::model::EngineOfferAsk {
                site: offer.site,
                host: offer.host,
                can_remember: offer.can_remember,
            });
        page.popups = self
            .popups
            .into_iter()
            .map(|popup| BlockedPopupItem {
                id: popup.id,
                url: popup.url,
                origin: popup.origin,
            })
            .collect();
        page
    }
}

fn external_app_ask_with_icon(
    request: &Value,
    app_icon: impl FnOnce(&str) -> Option<Arc<gpui::Image>>,
) -> Option<ExternalAppAsk> {
    let mut ask = external_app_ask(request)?;
    if ask.icon.is_none() {
        ask.icon = optional_text(request, "appPath").and_then(|path| app_icon(&path));
    }
    Some(ask)
}

pub fn autofill_ask(prompt: &ardia_engine::AutofillPrompt) -> AutofillAsk {
    let line = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        other => other.get("text").and_then(Value::as_str).map(str::to_owned),
    };
    AutofillAsk {
        id: prompt.id,
        kind: prompt.kind.clone(),
        title: prompt.title.clone(),
        message: prompt.message.clone(),
        accept: prompt.accept.clone(),
        decline: prompt.decline.clone(),
        footer: prompt.footer.clone(),
        lines: prompt.lines.iter().filter_map(line).collect(),
        changes: prompt
            .changes
            .iter()
            .map(|change| AutofillChange {
                from: text(change, "from"),
                to: text(change, "to"),
            })
            .collect(),
        new_label: prompt
            .extra
            .get("newLabel")
            .and_then(Value::as_str)
            .map(str::to_owned),
        old_label: prompt
            .extra
            .get("oldLabel")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

pub fn password_ask(prompt: &ardia_engine::PasswordPrompt) -> PasswordAsk {
    PasswordAsk {
        generation: prompt.generation(),
        origin: prompt.origin.clone(),
        username: prompt.username.clone(),
        usernames: prompt.usernames.clone(),
        password_length: prompt.password_length.unwrap_or_default(),
        federation: prompt.federation.clone().filter(|f| !f.is_empty()),
        update: prompt.state == "update",
    }
}

pub fn device_ask(chooser: &DeviceChooser) -> DeviceAsk {
    let extra = Value::Object(chooser.extra.clone());
    DeviceAsk {
        id: chooser.id,
        title: text(&extra, "title"),
        ok_label: text(&extra, "okLabel"),
        cancel_label: text(&extra, "cancelLabel"),
        no_options_text: text(&extra, "noOptionsText"),
        scanning_text: text(&extra, "scanningText"),
        refreshing: flag(&extra, "refreshing"),
        can_refresh: flag(&extra, "canRefresh"),
        adapter_off: flag(&extra, "adapterOff"),
        unauthorized: flag(&extra, "unauthorized"),
        both_buttons_enabled: flag(&extra, "bothButtonsEnabled"),
        show_signal: flag(&extra, "showSignal"),
        options: chooser
            .options
            .iter()
            .map(|option| DeviceOptionView {
                name: option.name.clone(),
                connected: option.connected,
                paired: option.paired,
                signal: option.signal.unwrap_or(-1),
            })
            .collect(),
    }
}

pub fn security_view(info: &SecurityInfo) -> SecurityView {
    let level = match info.level {
        SecurityLevel::Secure => model::SecurityLevel::Secure,
        SecurityLevel::Mixed => model::SecurityLevel::Mixed,
        SecurityLevel::Insecure => model::SecurityLevel::Insecure,
        SecurityLevel::CertificateError => model::SecurityLevel::CertificateError,
        SecurityLevel::Local => model::SecurityLevel::Local,
        SecurityLevel::None | SecurityLevel::Unknown => model::SecurityLevel::None,
    };
    let names = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let certificate = info.certificate.as_ref().map(|cert| {
        let subject = cert.get("subject").cloned().unwrap_or(Value::Null);
        let issuer = cert.get("issuer").cloned().unwrap_or(Value::Null);
        CertificateView {
            subject_common_name: text(&subject, "commonName"),
            subject_display_name: text(&subject, "displayName"),
            subject_organizations: names(subject.get("organizations")),
            issuer_common_name: text(&issuer, "commonName"),
            issuer_display_name: text(&issuer, "displayName"),
            issuer_organizations: names(issuer.get("organizations")),
            valid_from: cert
                .get("validFrom")
                .and_then(Value::as_f64)
                .unwrap_or_default(),
            valid_until: cert
                .get("validUntil")
                .and_then(Value::as_f64)
                .unwrap_or_default(),
            sha256: optional_text(cert, "sha256"),
        }
    });
    SecurityView {
        level,
        protocol: info.protocol.clone().filter(|p| !p.is_empty()),
        certificate,
    }
}

pub fn parse_selection(json: &str) -> Option<PageSelection> {
    let value: Value = serde_json::from_str(json).ok()?;
    let text = value.get("text")?.as_str()?.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    let rect = value.get("rect")?;
    let number = |key: &str| rect.get(key).and_then(Value::as_f64).unwrap_or_default() as f32;
    let rect = SelectionRect {
        x: number("x"),
        y: number("y"),
        width: number("width"),
        height: number("height"),
    };
    (rect.x.is_finite() && rect.y.is_finite()).then_some(PageSelection {
        text: text.chars().take(2000).collect(),
        rect,
    })
}

impl AppCoordinator {
    pub(crate) fn site_page_for(&self, tab: &TabId) -> Option<SitePage> {
        self.site_page_drawn_by(tab, crate::native_ui::file_icon_png)
    }

    pub(crate) fn site_page_drawn_by(
        &self,
        tab: &TabId,
        draw_app_icon: crate::library_actions::DrawFileIcon,
    ) -> Option<SitePage> {
        let sources = SitePageSources::read(&self.bridge.lock(), tab);
        Some(
            sources.page(|path| {
                self.file_icon_drawn_by(path, EXTERNAL_APP_ICON_POINTS, draw_app_icon)
            }),
        )
    }

    fn panel_origin(&self, tab: &TabId) -> Option<String> {
        self.store
            .snapshot()
            .tab(tab.as_str())
            .and_then(|t| model::site_origin(&t.url))
    }

    pub(crate) fn site_panel_for(&self, tab: &TabId) -> SitePanel {
        let origin = self.panel_origin(tab);
        let mut panel = self
            .bridge
            .lock()
            .site
            .panels
            .get(tab)
            .filter(|shown| shown.origin == origin)
            .map(|shown| shown.panel.clone())
            .unwrap_or_default();
        let host = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|t| ardia_state::omnibox::url::host_of(&t.url))
            .unwrap_or_default();
        panel.blocker = self
            .content_blocker_view()
            .map(|view| view.site_blocker(&host));
        panel.translate = self.translate_view_for(tab);
        panel
    }

    fn with_arc(&self, run: impl FnOnce(Arc<AppCoordinator>)) {
        if let Some(me) = self.weak().upgrade() {
            run(me);
        }
    }

    pub(crate) fn store_hidden(
        &self,
        tab: &TabId,
        hidden: Option<ardia_ui::site::model::HiddenList>,
    ) {
        self.store_panel(tab, |panel| panel.hidden = hidden);
    }

    fn store_panel(&self, tab: &TabId, change: impl FnOnce(&mut SitePanel)) {
        let origin = self.panel_origin(tab);
        {
            let mut bridge = self.bridge.lock();
            let shown = bridge.site.panels.entry(tab.clone()).or_default();
            if shown.origin != origin {
                if shown.panel != SitePanel::default() {
                    ardia_telemetry::counts::count("site_panels_dropped_after_navigation");
                }
                *shown = PagePanel {
                    origin,
                    panel: SitePanel::default(),
                };
            }
            change(&mut shown.panel);
        }
        self.signal.emit(HostTopics::SITE);
    }

    fn origin_and_dir(&self, tab: &TabId) -> Option<(String, String)> {
        self.origin_dir_and_profile(tab)
            .map(|(origin, dir, _)| (origin, dir))
    }

    fn origin_dir_and_profile(&self, tab: &TabId) -> Option<(String, String, String)> {
        let state = self.store.snapshot();
        let tab = state.tab(tab.as_str())?;
        let origin = model::site_origin(&tab.url)?;
        let dir = self.service_profile_dir(&tab.profile_id)?;
        Some((origin, dir, state.engine_profile(&tab.profile_id)))
    }

    fn site_settings_identity(&self, tab: &TabId) -> Option<(String, String, Option<String>)> {
        let (origin, dir) = self.origin_and_dir(tab)?;
        let page = crate::webkit::services::page_url(tab);
        Some((origin, dir, page))
    }

    pub(crate) fn refresh_site_panel_for(&self, tab: TabId) {
        let security = self
            .engine_tab(&tab)
            .zip(self.engine())
            .and_then(|(engine_tab, engine)| engine.security_info(engine_tab).ok())
            .or_else(|| self.webkit_security_info(&tab))
            .map(|info| security_view(&info));
        self.store_panel(&tab, |panel| {
            panel.security = security;
            panel.cleared = None;
        });
        self.reload_site_settings(&tab);
        self.refresh_content_blocker();
        self.refresh_hidden_elements(&tab);
    }

    fn reload_site_settings(&self, tab: &TabId) {
        if let Some(value) = self.webkit_private_site_settings(tab) {
            self.store_panel(tab, |panel| {
                panel.settings = Some(SiteSettings::from_json(&value))
            });
            return;
        }
        let (Some(engine), Some((origin, dir, profile))) =
            (self.engine(), self.origin_dir_and_profile(tab))
        else {
            return;
        };
        let asked = Some((
            origin.clone(),
            dir.clone(),
            crate::webkit::services::page_url(tab),
        ));
        let answers_for = crate::webkit::page::profile_of(tab)
            .map(|_| profile)
            .zip(crate::webkit::site_settings::origin_of(&origin));
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(&origin);
        let me = self.weak();
        let tab = tab.clone();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn(ardia_telemetry::counts::counting_in(consent, async move {
            let value = match reply.await {
                Ok(value) => value,
                Err(problem) => {
                    log::debug!("site settings didn't load: {problem}");
                    serde_json::Value::Null
                }
            };
            let value = value
                .get("settings")
                .filter(|settings| settings.is_object())
                .cloned()
                .unwrap_or(value);
            let settings = SiteSettings::from_json(&value);
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Some((profile, origin)) = &answers_for {
                me.note_webkit_answers_for(profile, origin, &value);
            }
            if me.site_settings_identity(&tab) != asked {
                ardia_telemetry::counts::count("site_settings_replies_for_a_left_page");
                return;
            }
            me.remember_webkit_policy(&tab, &value);
            me.store_panel(&tab, |panel| panel.settings = Some(settings));
        }));
    }

    pub(crate) fn turned_down_unasked(&self, request: &ardia_engine::PermissionRequest) -> bool {
        let blocks = self.store.snapshot().settings.block_notification_requests;
        if !blocks
            || request.permissions.is_empty()
            || request
                .permissions
                .iter()
                .any(|kind| kind != "notifications")
        {
            return false;
        }
        ardia_telemetry::counts::count("notification_requests_auto_denied");
        self.send(HostCommand::ResolvePermission {
            request: request.id.clone(),
            result: PermissionResult::Deny,
            remember: true,
        });
        true
    }

    fn set_site_setting(&self, tab: &TabId, kind: &str, value: &str) {
        self.set_site_setting_then(tab, kind, value, |_| {});
    }

    fn set_site_setting_then(
        &self,
        tab: &TabId,
        kind: &str,
        value: &str,
        once_saved: impl FnOnce(&AppCoordinator) + 'static,
    ) {
        if value == "block" {
            self.stop_blocked_webkit_capture(tab, kind);
        }
        if self.set_webkit_private_site_setting(tab, kind, value) {
            once_saved(self);
            self.reload_site_settings(tab);
            return;
        }
        let (Some(engine), Some((origin, dir))) = (self.engine(), self.origin_and_dir(tab)) else {
            return;
        };
        let reply = self.write_site_setting(
            Services::new(engine.as_ref(), &dir),
            &origin,
            Some((kind, value)),
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let saved = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            match saved {
                Ok(_) => once_saved(&me),
                Err(problem) => log::warn!("the site setting wasn't saved: {problem}"),
            }
            me.reload_site_settings(&tab);
        });
    }

    fn turn_auto_pip_off_only_here(&self, tab: &TabId) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let Some(window) = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.window_id.clone())
        else {
            return;
        };
        let turn_on = self.next_auto_pip_turn_on();
        let turned_on_meanwhile = Arc::new(AtomicBool::new(false));
        let seen = turned_on_meanwhile.clone();
        let watch = self.store.subscribe(
            ardia_state::Interest::Topics(ardia_state::Topics::SETTINGS),
            move |update| {
                if update.state.settings.auto_picture_in_picture {
                    seen.store(true, Ordering::Release);
                }
            },
        );
        self.set_site_setting_then(tab, model::AUTO_PIP, "block", move |me| {
            drop(watch);
            let state = me.store.snapshot();
            if turned_on_meanwhile.load(Ordering::Acquire)
                || me.bridge.lock().site.auto_pip_turn_on != turn_on
                || state.settings.auto_picture_in_picture
                || state.window(window.as_str()).is_none()
            {
                return;
            }
            if let Err(problem) = me.dispatch_action(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(model::AUTO_PIP, true),
                from_sync: false,
            }) {
                log::warn!("automatic picture in picture didn't turn back on: {problem}");
            }
        });
    }

    fn next_auto_pip_turn_on(&self) -> u64 {
        let mut bridge = self.bridge.lock();
        bridge.site.auto_pip_turn_on += 1;
        bridge.site.auto_pip_turn_on
    }

    fn keep_auto_pip_off_everywhere(&self) {
        self.next_auto_pip_turn_on();
        if !self.store.snapshot().settings.auto_picture_in_picture {
            return;
        }
        if let Err(problem) = self.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(model::AUTO_PIP, false),
            from_sync: false,
        }) {
            log::warn!("automatic picture in picture didn't turn off: {problem}");
        }
    }

    fn clear_site_data(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(current) = state.tab(tab.as_str()).cloned() else {
            return;
        };
        let (Some(engine), Some((origin, dir))) = (self.engine(), self.origin_and_dir(tab)) else {
            return;
        };
        let host = ardia_state::omnibox::url::host_of(&origin);
        let carry_profile = state.engine_profile(&current.profile_id);
        let asked = self.ask_in_window(
            &current.window_id,
            Confirmation {
                title: format!("Clear cookies and site data for {host}?"),
                message: "You'll be signed out of this site, and its offline data will be deleted."
                    .to_owned(),
                confirm: "Clear".to_owned(),
                destructive: true,
            },
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            if !asked.await.unwrap_or(false) {
                return;
            }
            let Some(me) = me.upgrade() else {
                return;
            };
            let container = current.container_id.as_ref().map(ToString::to_string);
            let outcome = me
                .clear_site_of(
                    engine,
                    &current.profile_id,
                    container.as_deref(),
                    dir,
                    carry_profile,
                    &origin,
                )
                .await;
            let (note, _) = site_clear_note(outcome.as_ref());
            let still_there = me
                .store
                .snapshot()
                .tab(tab.as_str())
                .is_some_and(|now| model::site_origin(&now.url).as_deref() == Some(&origin));
            if still_there {
                me.send(HostCommand::Reload(tab.clone(), false));
                me.note_site_cleared(&tab, note);
            }
        });
    }

    pub(crate) fn note_site_cleared(&self, tab: &TabId, note: String) {
        self.store_panel(tab, |panel| panel.cleared = Some(note));
    }

    fn answer_popups(&self, tab: &TabId, answer: PopupsAnswer) {
        let popups = self.bridge.lock().prompts.blocked_popups(tab);
        match answer {
            PopupsAnswer::AlwaysDeny => {
                if let Some(first) = popups.first() {
                    let origin = first.origin.clone();
                    if let (Some(engine), Some(dir)) = (
                        self.engine(),
                        self.store
                            .snapshot()
                            .tab(tab.as_str())
                            .and_then(|t| self.service_profile_dir(&t.profile_id)),
                    ) {
                        let reply = self.write_site_setting(
                            Services::new(engine.as_ref(), &dir),
                            &origin,
                            Some(("popups", "block")),
                        );
                        self.spawn(async move {
                            if let Err(problem) = reply.await {
                                log::warn!("pop-ups weren't blocked: {problem}");
                            }
                        });
                    }
                }
            }
            PopupsAnswer::OnlyOnce | PopupsAnswer::AlwaysAllow => {
                let always = answer == PopupsAnswer::AlwaysAllow;
                for popup in &popups {
                    self.open_blocked_popup(tab, &popup.id, always);
                }
            }
        }
        let mut bridge = self.bridge.lock();
        for popup in popups {
            bridge.prompts.take_popup(tab, &popup.id);
        }
        drop(bridge);
        self.signal.emit(HostTopics::SITE);
    }

    pub(crate) fn popup_was_blocked(&self, tab: &TabId, origin: &str, first: bool) {
        self.signal.emit(HostTopics::SITE);
        if !first {
            return;
        }
        let Some(window) = self.window_of(tab) else {
            return;
        };
        let (Some(engine), Some(dir)) = (
            self.engine(),
            self.store
                .snapshot()
                .tab(tab.as_str())
                .and_then(|t| self.service_profile_dir(&t.profile_id)),
        ) else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let ask = reply.await.map_or(true, |value| {
                value
                    .get("popups")
                    .and_then(|popups| popups.get("isDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            });
            let Some(me) = me.upgrade() else {
                return;
            };
            let state = me.store.snapshot();
            let active = state
                .window(window.as_str())
                .is_some_and(|w| w.active_tab() == Some(&tab) && w.chrome.popover.is_none());
            if ask && active {
                me.dispatch_quietly(ardia_state::Action::SetPopover {
                    window,
                    popover: Some(Popover::BlockedPopups),
                });
            }
        });
    }

    pub(crate) fn note_page_selection(&self, tab: &TabId, json: &str) {
        let selection = parse_selection(json);
        let changed = {
            let mut bridge = self.bridge.lock();
            let before = bridge.site.selections.get(tab).cloned();
            match &selection {
                Some(selection) => {
                    bridge
                        .site
                        .selections
                        .insert(tab.clone(), selection.clone());
                }
                None => {
                    bridge.site.selections.remove(tab);
                }
            }
            before != selection
        };
        if changed {
            self.signal.emit(HostTopics::SITE);
        }
    }

    pub(crate) fn page_selection_for(&self, tab: &TabId) -> Option<PageSelection> {
        self.bridge.lock().site.selections.get(tab).cloned()
    }

    pub(crate) fn selection_for_find_of(
        &self,
        tab: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let cached = self
            .page_selection_for(&tab)
            .map(|selection| selection.text);
        let reachable = crate::webkit::page::has(&tab)
            || (self.engine().is_some() && self.engine_tab(&tab).is_some());
        if !reachable {
            let _ = answer.send(cached);
            return reply;
        }
        let consent = crate::counted::token();
        let asked = self.find_selection_document(&tab);
        let read = self.evaluate_page(&tab, SELECTION_FOR_FIND_SCRIPT);
        let me = self.weak();
        self.spawn(async move {
            let live = match read.await {
                Some(Value::String(text)) => Some(text),
                Some(_) => Some(String::new()),
                None => None,
            };
            let same_page = me
                .upgrade()
                .is_some_and(|me| asked.is_some() && me.find_selection_document(&tab) == asked);
            if !same_page {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "find_selection_reads_for_a_left_page",
                    1,
                );
                let _ = answer.send(None);
                return;
            }
            if live.is_none() {
                ardia_telemetry::counts::add_for(consent.as_ref(), "find_selection_read_failed", 1);
            }
            let _ = answer.send(live.or(cached));
        });
        reply
    }

    fn find_selection_document(&self, tab: &TabId) -> Option<(Option<EngineTabId>, i32, String)> {
        if crate::webkit::page::has(tab) {
            return Some((None, 0, crate::webkit::services::page_url(tab)?));
        }
        let engine_tab = self.engine_tab(tab)?;
        let info = self.engine()?.tab_info(engine_tab).ok()?;
        Some((Some(engine_tab), info.committed_document_count, info.url))
    }

    fn external_request_url(&self, tab: &TabId, id: &str) -> Option<String> {
        self.bridge
            .lock()
            .prompts
            .entries(tab)
            .iter()
            .find_map(|entry| match entry {
                PromptEntry::ExternalApp {
                    request_id,
                    request,
                    ..
                } if request_id == id => Some(
                    request
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                _ => None,
            })
    }

    pub(crate) fn site_answer_for(&self, tab: TabId, answer: SiteAnswer) {
        match answer {
            SiteAnswer::ExternalApp { id, open, remember } => {
                let owns = self.bridge.lock().prompts.request(&id)
                    == Some((tab.clone(), RequestKind::ExternalApp));
                if owns {
                    let closes = !open
                        && self
                            .external_request_url(&tab, &id)
                            .is_some_and(|url| self.app_link_tab_closes_on_cancel(&tab, &url));
                    self.resolve_external(&id, open, remember);
                    if closes {
                        self.close_app_link_tab(tab);
                    }
                }
            }
            SiteAnswer::Verification { .. } => {}
            SiteAnswer::Popups(answer) => self.answer_popups(&tab, answer),
            SiteAnswer::OpenPopup(id) => {
                self.open_blocked_popup(&tab, &id, false);
                self.signal.emit(HostTopics::SITE);
            }
            SiteAnswer::ChooseDevice { chooser, index } => {
                self.device_action(chooser, |media| media.select_device(chooser, index))
            }
            SiteAnswer::CancelDevice(chooser) => self.device_action(chooser, |media| {
                media.device_chooser(chooser, DevicePickerAction::Cancel)
            }),
            SiteAnswer::RescanDevices(chooser) => self.device_action(chooser, |media| {
                media.device_chooser(chooser, DevicePickerAction::Refresh)
            }),
            SiteAnswer::BluetoothSettings(chooser) => self.device_action(chooser, |media| {
                media.device_chooser(chooser, DevicePickerAction::Settings)
            }),
            SiteAnswer::EngineOffer { accept, remember } => {
                self.answer_engine_offer(&tab, accept, remember)
            }
            SiteAnswer::SetPermission { kind, value } => {
                if kind == "sound" {
                    if let Err(problem) = self.dispatch_action(ardia_state::Action::SetSiteMuted {
                        tab: tab.clone(),
                        muted: value == SettingValue::Block,
                    }) {
                        log::debug!("the site's sound didn't change: {problem}");
                    }
                    let blocked = self
                        .site_panel_for(&tab)
                        .settings
                        .and_then(|s| s.get("sound"))
                        .is_some_and(|s| s.value == SettingValue::Block);
                    if value != SettingValue::Block && blocked {
                        self.set_site_setting(&tab, "sound", "default");
                    }
                } else {
                    self.set_site_setting(&tab, &kind, value.as_str());
                    if kind == "autoplay" {
                        match value {
                            SettingValue::Block => {
                                ardia_telemetry::counts::count("site_autoplay_blocks")
                            }
                            SettingValue::Allow => {
                                ardia_telemetry::counts::count("site_autoplay_allows")
                            }
                            _ => {}
                        }
                    }
                    if kind == "location" && value == SettingValue::Allow {
                        let window = self
                            .store
                            .snapshot()
                            .tab(tab.as_str())
                            .map(|t| t.window_id.clone());
                        self.ensure_location_permission(window);
                    }
                }
            }
            SiteAnswer::AutoPipOffOnlyHere => self.turn_auto_pip_off_only_here(&tab),
            SiteAnswer::AutoPipOffEverywhere => self.keep_auto_pip_off_everywhere(),
            SiteAnswer::SetBlocking(on) => self.set_site_blocking(&tab, on),
            SiteAnswer::ClearData => self.clear_site_data(&tab),
            SiteAnswer::RestoreHidden(filters) => self.restore_hidden(&tab, filters),
            SiteAnswer::HideElement => self.start_hiding_element(&tab),
            SiteAnswer::Translate => self.with_arc(|me| {
                me.translate_page_to(tab, None, crate::translate::TranslateOrigin::SiteControls)
            }),
            SiteAnswer::TranslateTo(language) => self.with_arc(|me| {
                me.translate_page_to(
                    tab,
                    Some(language),
                    crate::translate::TranslateOrigin::ButtonMenu,
                )
            }),
            SiteAnswer::ShowOriginal => self.with_arc(|me| me.show_original(tab)),
            SiteAnswer::ToggleTranslation => self.with_arc(|me| {
                me.toggle_translation(tab, crate::translate::TranslateOrigin::Button)
            }),
            SiteAnswer::NeverTranslate(never) => {
                self.with_arc(|me| me.set_never_translate(&tab, never))
            }
            SiteAnswer::SearchSelection { .. } | SiteAnswer::DismissSelection => {
                self.bridge.lock().site.selections.remove(&tab);
            }
        }
    }

    fn device_action(
        &self,
        chooser: i32,
        run: impl FnOnce(
            ardia_engine::services::Media<'_, dyn ardia_engine::BrowserEngine>,
        ) -> ardia_engine::EngineResult<()>,
    ) {
        let Some(engine) = self.engine() else {
            return;
        };
        if let Err(problem) = run(Services::new(engine.as_ref(), "").media()) {
            log::warn!("device chooser {chooser} didn't take the answer: {problem}");
        }
    }

    pub(crate) fn drop_page_requests(&self, tab: &TabId, webkit: bool) {
        let dropped = self
            .bridge
            .lock()
            .prompts
            .forget_requests_of(tab, |id, _| id.starts_with("wk-") == webkit);
        self.settle_dropped_requests(Some(tab), "site_prompts_dropped_with_page", dropped);
    }

    pub(crate) fn drop_app_link_asks_of_left_document(
        &self,
        tab: Option<&TabId>,
        chromium_page: Option<EngineTabId>,
    ) {
        let dropped = {
            let mut bridge = self.bridge.lock();
            let mut dropped: Vec<(String, RequestKind)> = chromium_page
                .map(|page| bridge.prompts.forget_held_external_apps(page))
                .unwrap_or_default()
                .into_iter()
                .map(|id| (id, RequestKind::ExternalApp))
                .collect();
            if let Some(tab) = tab {
                let webkit = chromium_page.is_none();
                dropped.extend(bridge.prompts.forget_requests_of(tab, |id, kind| {
                    kind == RequestKind::ExternalApp && id.starts_with("wk-") == webkit
                }));
            }
            dropped
        };
        self.settle_dropped_requests(tab, "app_link_asks_dropped_on_navigation", dropped);
    }

    fn settle_dropped_requests(
        &self,
        tab: Option<&TabId>,
        counter: &'static str,
        dropped: Vec<(String, RequestKind)>,
    ) {
        if dropped.is_empty() {
            return;
        }
        ardia_telemetry::counts::add(counter, dropped.len() as u64);
        let engine = self.engine();
        for (id, kind) in &dropped {
            match kind {
                RequestKind::Permission => crate::control_decide::forget_permission(id),
                RequestKind::ExternalApp if id.starts_with("wk-external-") => {
                    crate::webkit::page::resolve_external(id, false, false);
                }
                RequestKind::ExternalApp => {
                    if let Some(engine) = &engine
                        && let Err(problem) = engine.resolve_external_app(id, false, false)
                    {
                        log::debug!("the retired page's app link ask was already gone: {problem}");
                        engine
                            .events()
                            .settle_prompt(&ardia_engine::PromptKey::ExternalApp(id.clone()));
                    }
                }
            }
        }
        if let Some(tab) = tab {
            self.publish_prompts(tab);
        }
    }

    fn resolve_external(&self, request_id: &str, open: bool, remember: bool) {
        if request_id.starts_with("wk-external-") {
            crate::webkit::page::resolve_external(request_id, open, remember);
            let tab = self.bridge.lock().prompts.settle_request(request_id);
            if let Some(tab) = tab {
                self.publish_prompts(&tab);
            }
            return;
        }
        self.send(HostCommand::ResolvePermission {
            request: request_id.to_owned(),
            result: if open {
                PermissionResult::Accept
            } else {
                PermissionResult::Deny
            },
            remember,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn auto_pip_everywhere(world: &crate::tab_lifecycle::tests::World) -> bool {
        world
            .app
            .store()
            .snapshot()
            .settings
            .auto_picture_in_picture
    }

    fn set_auto_pip_everywhere(world: &crate::tab_lifecycle::tests::World, on: bool) {
        world
            .app
            .dispatch_quietly(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(model::AUTO_PIP, on),
                from_sync: false,
            });
        world.pump();
        assert_eq!(auto_pip_everywhere(world), on);
    }

    #[derive(Clone, Copy, PartialEq)]
    enum WhilePending {
        Nothing,
        ToggleOnThenOff,
        ChooseOffEverywhere,
        CloseItsWindow,
    }

    fn off_only_here(accepts: bool, meanwhile: WhilePending) -> bool {
        use std::sync::atomic::{AtomicBool, Ordering};
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(1);
        let tab = world.hidden[0].clone();
        let blocked_here = Arc::new(AtomicBool::new(false));
        let blocked = blocked_here.clone();
        let reloads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reloaded = reloads.clone();
        world
            .engine
            .set_service_handler("ac_site_settings_get", move |_, _| {
                reloaded.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ model::AUTO_PIP: { "value": "allow", "isDefault": true } }))
            });
        world
            .engine
            .set_service_handler("ac_site_settings_set", move |_, args| {
                if !accepts {
                    return Err(ardia_engine::EngineError::failed("rejected"));
                }
                blocked.store(
                    args["type"] == model::AUTO_PIP && args["value"] == "block",
                    Ordering::SeqCst,
                );
                Ok(json!({ "ok": true }))
            });
        set_auto_pip_everywhere(&world, false);
        if meanwhile == WhilePending::CloseItsWindow {
            world.app.dispatch_quietly(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://other.example/".into()),
                frame: None,
            });
            world.pump();
        }
        world.engine.gate().hold_services(&["ac_site_settings_set"]);
        world
            .app
            .site_answer_for(tab.clone(), SiteAnswer::AutoPipOffOnlyHere);
        world.pump();
        world.app.poll_parked();
        assert!(
            !auto_pip_everywhere(&world),
            "the switch waits for the site block to be saved"
        );
        match meanwhile {
            WhilePending::Nothing => {}
            WhilePending::ToggleOnThenOff => {
                set_auto_pip_everywhere(&world, true);
                set_auto_pip_everywhere(&world, false);
            }
            WhilePending::ChooseOffEverywhere => {
                world
                    .app
                    .site_answer_for(tab, SiteAnswer::AutoPipOffEverywhere);
                world.pump();
                assert!(!auto_pip_everywhere(&world));
            }
            WhilePending::CloseItsWindow => {
                let window = world
                    .app
                    .store()
                    .snapshot()
                    .tab(tab.as_str())
                    .map(|t| t.window_id.clone())
                    .expect("the tab's window");
                world
                    .app
                    .dispatch_quietly(ardia_state::Action::CloseWindow { window });
                world.pump();
                assert!(!world.app.store().snapshot().window_order.is_empty());
            }
        }
        let held = world.engine.gate().held();
        assert_eq!(held.len(), 1, "one site write waits on the engine");
        let parked = world.app.poll_parked();
        let reloads_before = reloads.load(Ordering::SeqCst);
        assert!(world.engine.gate().release(held[0].id));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while world.app.poll_parked() >= parked && std::time::Instant::now() < deadline {
            world.pump();
            std::thread::yield_now();
        }
        world.pump();
        assert!(
            world.app.poll_parked() < parked,
            "the save reply was consumed"
        );
        assert!(world.engine.gate().held().is_empty());
        if meanwhile != WhilePending::CloseItsWindow {
            assert!(
                reloads.load(Ordering::SeqCst) > reloads_before,
                "the panel reloads once the reply is handled"
            );
        }
        assert_eq!(blocked_here.load(Ordering::SeqCst), accepts);
        auto_pip_everywhere(&world)
    }

    #[test]
    fn off_for_this_site_turns_auto_pip_back_on_only_once_the_site_block_is_saved() {
        assert!(
            !off_only_here(false, WhilePending::Nothing),
            "a rejected site block leaves Auto PiP off everywhere"
        );
        assert!(off_only_here(true, WhilePending::Nothing));
    }

    #[test]
    fn a_global_choice_made_while_the_site_block_saves_wins() {
        assert!(
            !off_only_here(true, WhilePending::ToggleOnThenOff),
            "turning Auto PiP on and off again while the save is pending keeps it off"
        );
    }

    #[test]
    fn off_everywhere_chosen_while_the_site_block_saves_stays_off() {
        assert!(
            !off_only_here(true, WhilePending::ChooseOffEverywhere),
            "Off Everywhere cancels the pending turn-on from Off for This Site"
        );
    }

    #[test]
    fn closing_the_window_cancels_turning_auto_pip_back_on() {
        assert!(
            !off_only_here(true, WhilePending::CloseItsWindow),
            "the save lands but the closed window's choice no longer turns Auto PiP on"
        );
    }

    #[test]
    fn each_external_app_request_is_counted_as_a_prompt_or_as_one_with_no_app() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = crate::tab_lifecycle::tests::World::new(1);
        let tab = world.engine_tab(&world.hidden[0]);
        ardia_telemetry::counts::take(consent.as_ref());
        let ask = |request: Value| {
            world
                .engine
                .emit(EngineEvent::ExternalAppRequest { tab, request });
            world.pump();
        };
        ask(json!({ "id": "x1", "app": "Zoom", "title": "Open Zoom?" }));
        ask(json!({ "id": "x2", "title": "Open this link?" }));
        ask(json!({ "id": "x3", "app": "", "title": "Open this link?" }));
        let counts = ardia_telemetry::counts::take(consent.as_ref());
        let field = |name: &str| counts.get(name).and_then(Value::as_u64).unwrap_or(0);
        assert_eq!(field("external_app_prompts"), 1);
        assert_eq!(field("external_app_requests_without_app"), 2);
        drop(started);
    }

    #[test]
    fn binding_a_tab_replays_only_app_links_from_its_current_document() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, GlobalCommand};
        for navigates in [false, true] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let world = crate::tab_lifecycle::tests::World::new(1);
            let tab = world.hidden[0].clone();
            let page = world.engine_tab(&tab);
            let window = world.app.window_of(&tab).expect("window");
            world.app.unbind_tab(&tab);
            world.engine.emit(EngineEvent::ExternalAppRequest {
                tab: page,
                request: json!({ "id": "before-listing", "app": "Music", "title": "Open Music?" }),
            });
            world.pump();
            assert!(
                world
                    .app
                    .bridge
                    .lock()
                    .prompts
                    .holds(&ardia_engine::PromptKey::ExternalApp(
                        "before-listing".into()
                    ))
            );
            if navigates {
                world
                    .engine
                    .load_url(page, "https://next.example", true)
                    .expect("navigated");
            }
            world.app.bind_tab(&tab, page, &window);
            assert_eq!(
                world
                    .app
                    .site_page_for(&tab)
                    .and_then(|page| page.external_app)
                    .map(|ask| ask.id),
                (!navigates).then(|| "before-listing".to_owned())
            );
            world.pump();
            assert_eq!(
                world
                    .engine
                    .calls()
                    .iter()
                    .filter(|call| **call
                        == MockCall::Global(GlobalCommand::ResolveExternalApp {
                            request_id: "before-listing".into(),
                            open: false,
                            remember: false,
                        }))
                    .count(),
                usize::from(navigates)
            );
        }
    }

    #[test]
    fn an_app_link_ask_leaves_when_its_tab_commits_another_document() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, GlobalCommand, PromptKey};
        let world = crate::tab_lifecycle::tests::World::new(1);
        let tab = world.hidden[0].clone();
        let page = world.engine_tab(&tab);
        world.engine.emit(EngineEvent::ExternalAppRequest {
            tab: page,
            request: json!({ "id": "x-left", "app": "Zoom", "title": "Open Zoom?" }),
        });
        world.pump();
        let asks = |world: &crate::tab_lifecycle::tests::World| {
            world
                .app
                .site_page_for(&tab)
                .and_then(|page| page.external_app)
        };
        assert!(asks(&world).is_some());
        assert!(
            world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-left".into()))
        );
        world
            .engine
            .emit(EngineEvent::DocumentCommitted { tab: page });
        world.pump();
        assert_eq!(world.app.engine_tab(&tab), Some(page));
        assert!(
            asks(&world).is_none(),
            "the next document in the same tab doesn't inherit the ask"
        );
        assert!(
            !world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-left".into())),
            "the engine ledger no longer holds the left document's ask"
        );
        assert!(
            world
                .engine
                .calls()
                .contains(&MockCall::Global(GlobalCommand::ResolveExternalApp {
                    request_id: "x-left".into(),
                    open: false,
                    remember: false,
                })),
            "the engine received a decline for the left document's ask"
        );
    }

    #[test]
    fn an_app_link_ask_leaves_with_the_page_a_profile_move_retires() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, GlobalCommand, PromptKey};
        use ardia_state::actions::Action;
        let world = crate::tab_lifecycle::tests::World::new(1);
        let tab = world.hidden[0].clone();
        let work = world
            .app
            .dispatch_quietly(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .and_then(|outcome| outcome.profile)
            .expect("a profile");
        world.pump();
        let old_page = world.engine_tab(&tab);
        world.engine.emit(EngineEvent::ExternalAppRequest {
            tab: old_page,
            request: json!({ "id": "x-moved", "app": "Zoom", "title": "Open Zoom?" }),
        });
        world.pump();
        let asks = |world: &crate::tab_lifecycle::tests::World| {
            world
                .app
                .site_page_for(&tab)
                .and_then(|page| page.external_app)
        };
        assert!(asks(&world).is_some());
        assert!(
            world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-moved".into()))
        );
        world.app.dispatch_quietly(Action::MoveTabsToProfile {
            tabs: vec![tab.clone()],
            profile: work,
            before: None,
            background: true,
        });
        world.pump();
        assert_ne!(world.app.engine_tab(&tab), Some(old_page));
        assert!(
            asks(&world).is_none(),
            "the new page doesn't inherit the old page's ask"
        );
        assert!(
            !world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-moved".into())),
            "the engine ledger no longer holds the retired page's ask"
        );
        assert!(
            world
                .engine
                .calls()
                .contains(&MockCall::Global(GlobalCommand::ResolveExternalApp {
                    request_id: "x-moved".into(),
                    open: false,
                    remember: false,
                })),
            "the engine received a decline for the retired page's ask"
        );
    }

    #[test]
    fn an_overflow_resync_settles_an_app_link_ask_only_when_its_document_committed() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{
            BrowserEngine, DEFAULT_EVENT_CAPACITY, EngineTabId, GlobalCommand, PromptKey,
        };
        for (n, navigates) in [false, true].into_iter().enumerate() {
            let world = crate::tab_lifecycle::tests::World::new(1);
            let tab = world.hidden[0].clone();
            let page = world.engine_tab(&tab);
            world.engine.emit(EngineEvent::ExternalAppRequest {
                tab: page,
                request: json!({ "id": "x-overflow", "app": "Zoom", "title": "Open Zoom?" }),
            });
            world.pump();
            assert!(
                world
                    .app
                    .site_page_for(&tab)
                    .and_then(|page| page.external_app)
                    .is_some()
            );
            if navigates {
                world
                    .engine
                    .load_url(page, "https://next.example", true)
                    .expect("navigated");
            }
            for closed in 0..(DEFAULT_EVENT_CAPACITY as u64 * 4 + 1) {
                world.engine.emit(EngineEvent::TabWillClose {
                    tab: EngineTabId::from_raw(30_000_000 * (n as u64 + 1) + closed)
                        .expect("an id"),
                });
            }
            world.pump();
            assert_eq!(
                world
                    .app
                    .site_page_for(&tab)
                    .and_then(|page| page.external_app)
                    .is_some(),
                !navigates
            );
            assert_eq!(
                world
                    .engine
                    .events()
                    .has_open_prompt(&PromptKey::ExternalApp("x-overflow".into())),
                !navigates
            );
            assert_eq!(
                world.engine.calls().contains(&MockCall::Global(
                    GlobalCommand::ResolveExternalApp {
                        request_id: "x-overflow".into(),
                        open: false,
                        remember: false,
                    }
                )),
                navigates
            );
        }
    }

    #[test]
    fn answering_external_app_resolves_the_exact_displayed_request_id() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, GlobalCommand, PromptKey};
        let world = crate::tab_lifecycle::tests::World::new(1);
        let tab = world.hidden[0].clone();
        let page = world.engine_tab(&tab);
        world.engine.emit(EngineEvent::ExternalAppRequest {
            tab: page,
            request: json!({ "id": "x-first", "app": "Zoom", "title": "Open Zoom?" }),
        });
        world.engine.emit(EngineEvent::ExternalAppRequest {
            tab: page,
            request: json!({ "id": "x-second", "app": "Slack", "title": "Open Slack?" }),
        });
        world.pump();
        let shown = world
            .app
            .site_page_for(&tab)
            .and_then(|page| page.external_app)
            .expect("displayed external app ask");
        assert_eq!(shown.id, "x-second");
        world.app.site_answer_for(
            tab.clone(),
            SiteAnswer::ExternalApp {
                id: shown.id,
                open: true,
                remember: true,
            },
        );
        assert!(world.engine.calls().contains(&MockCall::Global(
            GlobalCommand::ResolveExternalApp {
                request_id: "x-second".into(),
                open: true,
                remember: true,
            }
        )));
        assert!(!world.engine.calls().iter().any(|call| matches!(
            call,
            MockCall::Global(GlobalCommand::ResolveExternalApp { request_id, .. })
                if request_id == "x-first"
        )));
        assert!(
            !world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-second".into()))
        );
        assert!(
            world
                .engine
                .events()
                .has_open_prompt(&PromptKey::ExternalApp("x-first".into()))
        );
        let next = world
            .app
            .site_page_for(&tab)
            .and_then(|page| page.external_app)
            .expect("earlier ask remains until answered");
        assert_eq!(next.id, "x-first");
        world.app.site_answer_for(
            tab,
            SiteAnswer::ExternalApp {
                id: "x-second".into(),
                open: true,
                remember: false,
            },
        );
        assert!(!world.engine.calls().iter().any(|call| matches!(
            call,
            MockCall::Global(GlobalCommand::ResolveExternalApp { request_id, .. })
                if request_id == "x-first"
        )));
    }

    #[test]
    fn site_settings_for_a_page_the_tab_left_are_kept_off_its_new_page() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;
        use ardia_state::ids::IdGen;

        use ardia_state::windows::WindowKind;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "site-s6",
        )));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        app.pump();
        let window = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://s6-left.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        app.pump();
        let state = app.store().snapshot();
        let tab = state.active_tab(window.as_str()).unwrap().id.clone();
        let profile = state.engine_profile(&state.tab(tab.as_str()).unwrap().profile_id);
        let mover = (app.weak(), tab.clone());
        mock.set_service_handler("ac_site_settings_get", move |_, args| {
            if args["origin"] != "https://s6-left.example" {
                return Ok(json!({}));
            }
            if let Some(app) = mover.0.upgrade() {
                app.dispatch_action(Action::UpdatePage {
                    tab: mover.1.clone(),
                    update: ardia_state::actions::PageUpdate {
                        url: Some("https://s6-moved.example/".into()),
                        ..Default::default()
                    },
                })
                .unwrap();
            }
            Ok(json!({ "javascript": { "value": "block", "isDefault": false } }))
        });
        app.refresh_site_panel_for(tab.clone());
        assert_eq!(
            app.store().snapshot().tab(tab.as_str()).unwrap().url,
            "https://s6-moved.example/"
        );
        for _ in 0..5 {
            app.pump();
            app.poll_parked();
        }
        assert!(
            crate::webkit::site_settings::policy(&profile, "https://s6-moved.example").javascript,
            "the left page's rules were cached under the new page"
        );
        let shown = app.site_panel_for(&tab).settings;
        assert!(
            shown.is_none_or(|settings| settings.get("javascript").is_none()),
            "the panel showed the left page's settings for the new page"
        );
    }

    #[test]
    fn selections_parse_from_the_page_script_message() {
        let selection = parse_selection(
            &json!({"text": "  hello  ", "rect": {"x": 1, "y": 2, "width": 3, "height": 4}})
                .to_string(),
        )
        .expect("a selection");
        assert_eq!(selection.text, "hello");
        assert_eq!(selection.rect.height, 4.0);
        assert!(parse_selection("null").is_none());
        assert!(parse_selection(&json!({"text": "", "rect": {}}).to_string()).is_none());
    }

    #[test]
    fn site_page_borrows_only_the_latest_open_chooser_for_its_engine_tab() {
        let world = crate::tab_lifecycle::tests::World::new(2);
        let tab = &world.hidden[0];
        let owner = world.engine_tab(tab);
        let other = world.engine_tab(&world.hidden[1]);
        let selected = || {
            world
                .app
                .site_page_for(tab)
                .unwrap()
                .device
                .map(|ask| ask.id)
        };
        assert_eq!(selected(), None);
        for (id, page) in [
            (1, Some(owner)),
            (2, Some(owner)),
            (3, Some(other)),
            (4, None),
        ] {
            world
                .app
                .bridge
                .lock()
                .prompts
                .hold(EngineEvent::DeviceChooser {
                    tab: page,
                    chooser: DeviceChooser {
                        id,
                        open: true,
                        ..Default::default()
                    },
                });
        }
        assert_eq!(selected(), Some(2));
        world
            .app
            .bridge
            .lock()
            .prompts
            .release(&ardia_engine::PromptKey::DeviceChooser(2));
        assert_eq!(selected(), Some(1));
        world.app.drop_tab_held_prompts(owner);
        assert_eq!(selected(), None);
    }

    #[test]
    fn an_external_app_prompt_takes_its_icon_from_the_app_path_only_when_none_was_sent() {
        let asked = std::cell::RefCell::new(Vec::new());
        let drawn = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]));
        let look = |path: &str| {
            asked.borrow_mut().push(path.to_owned());
            Some(Arc::clone(&drawn))
        };
        let from_path = external_app_ask_with_icon(
            &json!({"id": "wk-external-1", "app": "Zoom", "appPath": "/Applications/zoom.us.app"}),
            look,
        )
        .expect("an app");
        assert!(
            from_path
                .icon
                .is_some_and(|icon| Arc::ptr_eq(&icon, &drawn))
        );
        assert_eq!(
            *asked.borrow(),
            vec!["/Applications/zoom.us.app".to_owned()]
        );
        let sent = external_app_ask_with_icon(
            &json!({"id": "x", "app": "Zoom", "appPath": "/Applications/zoom.us.app", "icon": "data:image/png;base64,iVBORw0KGgo="}),
            |_| panic!("a sent icon is never looked up again"),
        )
        .expect("an app");
        assert!(sent.icon.is_some_and(|icon| !Arc::ptr_eq(&icon, &drawn)));
        let pathless = external_app_ask_with_icon(&json!({"id": "x", "app": "Zoom"}), |_| {
            panic!("no app path means no lookup")
        })
        .expect("an app");
        assert!(pathless.icon.is_none());
        let failed = external_app_ask_with_icon(
            &json!({"id": "x", "app": "Zoom", "appPath": "/Missing.app"}),
            |_| None,
        )
        .expect("an app");
        assert!(failed.icon.is_none(), "a failed lookup keeps the app glyph");
        assert!(
            external_app_ask_with_icon(&json!({"id": "x", "appPath": "/A.app"}), |_| {
                panic!("an ask without an app is never drawn")
            })
            .is_none()
        );
    }

    #[test]
    fn engine_prompts_map_to_site_page_asks() {
        let chooser: DeviceChooser = serde_json::from_value(json!({
            "id": 3, "open": true, "title": "Pick a device", "canRefresh": true,
            "showSignal": 1, "options": [{"name": "Pen", "paired": true, "signal": 2}]
        }))
        .expect("chooser");
        let ask = device_ask(&chooser);
        assert_eq!(ask.title, "Pick a device");
        assert!(ask.can_refresh && ask.show_signal);
        assert_eq!(ask.options[0].signal, 2);
        assert!(external_app_ask(&json!({"id": "x", "title": "Open Zoom?"})).is_none());
        let external = external_app_ask(
            &json!({"id": "x", "app": "Zoom", "title": "Open Zoom?", "remember": "Always"}),
        )
        .expect("an app");
        assert_eq!(external.remember.as_deref(), Some("Always"));
        assert!(external.icon.is_none());
        let password = password_ask(&ardia_engine::PasswordPrompt {
            state: "update".into(),
            origin: "https://a".into(),
            password_length: Some(8),
            ..ardia_engine::PasswordPrompt::default()
        });
        assert!(password.update);
        assert_eq!(password.password_length, 8);
        let info: SecurityInfo = serde_json::from_value(json!({
            "level": "secure", "url": "https://a", "protocol": "TLS 1.3",
            "certificate": {"subject": {"commonName": "a"}, "issuer": {"commonName": "CA", "organizations": ["Let's Encrypt"]}, "validFrom": 0, "validUntil": 1}
        }))
        .expect("info");
        let view = security_view(&info);
        assert_eq!(view.level, model::SecurityLevel::Secure);
        assert_eq!(
            view.certificate.map(|c| c.issuer_organizations),
            Some(vec!["Let's Encrypt".to_owned()])
        );
    }
}
