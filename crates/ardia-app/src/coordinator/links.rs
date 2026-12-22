use std::sync::atomic::Ordering;

use ardia_engine::LinkActivation;
use ardia_state::TabId;
use ardia_state::actions::{Action, ActionError, PageUpdate};
use ardia_state::air_traffic::OpenAs;
use ardia_state::windows::WindowKind;

use super::{AppCoordinator, ShellEffect};
use crate::links::{
    AppLinkAction, Batch, LinkOptions, LinkOrigin, LinkPlan, admit_incoming_url, app_link_action,
    plan_link,
};

impl AppCoordinator {
    pub fn queue_urls(&self, urls: impl IntoIterator<Item = String>) {
        let id = self.new_link_batch();
        self.queue_batch(id, urls.into_iter().collect());
    }

    pub(crate) fn queue_record(&self, record: crate::instance::QueuedRecord) {
        let id = self.new_link_batch();
        self.queued_records.add(id, record.file, record.urls.len());
        self.queue_batch(id, record.urls);
    }

    fn queue_batch(&self, id: u64, urls: Vec<String>) {
        let len = urls.len();
        self.pending_urls.lock().extend(
            urls.into_iter()
                .enumerate()
                .map(|(index, url)| crate::counted::Counted::new((url, Batch { index, len, id }))),
        );
        self.wake();
    }

    pub(crate) fn new_link_batch(&self) -> u64 {
        self.next_link_batch.fetch_add(1, Ordering::Relaxed)
    }

    fn settle_link(&self, batch: Batch, link: Option<crate::links::SettledLink>) {
        let (single, opened) = self.link_batches.lock().settle(batch, link);
        if let Some(link) = single {
            link(self, &opened);
        }
        self.open_due_links(batch, &opened);
        self.queued_records.link_settled(batch.id);
        self.release_quit_for_a_decision();
    }

    fn open_due_links(&self, batch: Batch, opened: &crate::links::BatchOpened) {
        loop {
            let Some(link) = self.link_batches.lock().next_due(batch) else {
                return;
            };
            link(self, opened);
        }
    }

    pub(crate) fn hold_link_batch(&self, batch: Batch) {
        self.queued_records.hold(batch.id);
        self.link_batches.lock().hold(batch);
    }

    pub(crate) fn release_link_batch(&self, batch: Batch, open_due: bool) {
        let opened = self.link_batches.lock().resume(batch);
        if let Some(opened) = opened.filter(|_| open_due) {
            self.open_due_links(batch, &opened);
        }
        self.queued_records.release(batch.id);
        self.release_quit_for_a_decision();
    }

    pub(crate) fn hold_quit_for_a_decision(&self) {
        self.link_batches.lock().arrived();
    }

    pub(crate) fn release_quit_for_a_decision(&self) {
        if self.link_batches.lock().decided() {
            self.effect(ShellEffect::WindowsRanOut);
        }
    }

    pub(crate) fn hold_quit_for_undecided_links(&self) -> bool {
        self.link_batches.lock().hold_quit()
    }

    #[cfg(test)]
    pub(crate) fn links_wait_on_hooks(&self) -> bool {
        self.link_batches.lock().undecided()
    }

    pub(super) fn load_navigation(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(url) = state
            .tab(tab.as_str())
            .and_then(|t| t.live.navigation.clone().or_else(|| Some(t.url.clone())))
            .filter(|url| !url.is_empty())
        else {
            return;
        };
        self.load_into_tab(tab, &url);
    }

    pub(super) fn return_to_pinned(&self, tab: TabId) -> Result<Action, ActionError> {
        let state = self.store.snapshot();
        let listed = state
            .tab(tab.as_str())
            .ok_or_else(|| ActionError::NoTab(tab.to_string()))?;
        let home = listed
            .pinned_url
            .clone()
            .filter(|home| !ardia_state::tabs::is_blank_address(home))
            .ok_or(ActionError::Invalid("this tab has no pinned address"))?;
        if !listed.url.is_empty() && !ardia_state::actions::left_pinned_page(&listed.url, &home) {
            return Err(ActionError::Invalid(
                "the tab is already at its pinned address",
            ));
        }
        Ok(Action::Navigate { tab, input: home })
    }

    fn load_into_tab(&self, tab: &TabId, url: &str) -> bool {
        if url.is_empty() {
            return true;
        }
        self.bridge.lock().leave_engine_new_tab(tab);
        if let Some(page) = ardia_ui::InternalPage::of(url) {
            self.show_internal_page(tab, &page);
            return true;
        }
        if self.leaves_internal_page_in_place(tab, url) {
            return true;
        }
        if self.webkit_load(tab, url) {
            return true;
        }
        let engine_tab = self.bridge.lock().tabs.by_left(tab).copied();
        if let (Some(engine_tab), Some(engine)) = (engine_tab, self.engine()) {
            let target = ardia_state::omnibox::url::to_engine_url(url);
            if let Err(problem) = engine.load_url(engine_tab, &target, true) {
                log::warn!("{tab} couldn't load {url}: {problem}");
                return false;
            }
        }
        true
    }

    pub fn open_url(&self, url: &str) -> bool {
        self.open_url_at(url, Batch::SINGLE)
    }

    pub fn open_url_at(&self, url: &str, batch: Batch) -> bool {
        self.open_url_activated(url, batch, LinkActivation::Normal)
    }

    pub(crate) fn open_url_activated(
        &self,
        url: &str,
        batch: Batch,
        activation: LinkActivation,
    ) -> bool {
        let front_incognito = crate::links::front_incognito(&self.store.snapshot());
        self.open_url_seen(url, batch, front_incognito, activation)
    }

    pub(crate) fn open_url_seen(
        &self,
        url: &str,
        batch: Batch,
        front_incognito: Option<crate::links::FrontIncognito>,
        activation: LinkActivation,
    ) -> bool {
        self.link_batches.lock().arrived();
        let state = self.store.snapshot();
        let scripted =
            state.settings.allow_javascript_from_apple_events && crate::links::runs_javascript(url);
        let Some(url) = scripted
            .then(|| url.to_owned())
            .or_else(|| admit_incoming_url(url))
        else {
            ardia_telemetry::counts::count("incoming_links_refused");
            log::info!("refused a link from another app that Ardia doesn't open");
            self.settle_link(batch, None);
            return false;
        };
        let source = crate::link_sources::take(&url);
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::link_sources::note(dir, &source);
        }
        let origin = LinkOrigin {
            return_to: crate::little_handoff::app_for_link(source.bundle_id.as_deref()),
            activation,
        };
        drop(state);
        let ask = crate::control_decide::OpeningAsk {
            url: url.clone(),
            via: "external",
            window: None,
            tab: None,
            profile: None,
        };
        self.decide_opening_then(ask, move |me, verdict| {
            let rewritten = matches!(&verdict, Some(crate::control_decide::Opening::Url(target)) if target != &url);
            let url = match verdict {
                Some(crate::control_decide::Opening::Cancel) => return me.settle_link(batch, None),
                Some(crate::control_decide::Opening::Url(target)) if target != url => {
                    match admit_incoming_url(&target) {
                        Some(target) => target,
                        None => {
                            ardia_telemetry::counts::count("incoming_links_refused");
                            log::info!("refused a rewritten link Ardia doesn't open");
                            return me.settle_link(batch, None);
                        }
                    }
                }
                Some(crate::control_decide::Opening::Url(_)) | None => url,
            };
            if let Some(AppLinkAction::Settings(destination)) = app_link_action(&url) {
                return me.settle_link(
                    batch,
                    Some(Box::new(move |me: &AppCoordinator, _| {
                        ardia_telemetry::counts::count("incoming_links_settings");
                        me.effect(ShellEffect::OpenSettings {
                            destination,
                            activate: origin.activation != LinkActivation::Background,
                        });
                    })),
                );
            }
            me.route_external_link(url, source, batch, origin, front_incognito, rewritten);
        });
        true
    }

    fn route_external_link(
        &self,
        url: String,
        source: ardia_state::air_traffic::LinkSource,
        batch: Batch,
        origin: LinkOrigin,
        front_incognito: Option<crate::links::FrontIncognito>,
        rewritten: bool,
    ) {
        let mut options = LinkOptions {
            rewritten,
            ..Default::default()
        };
        let state = self.store.snapshot();
        let decision = state.route_link(&url, &source);
        if matches!(
            decision.by,
            Some(ardia_state::air_traffic::RoutedBy::Rule(_))
        ) {
            let plan = plan_link(&state, &url, &source, batch, None);
            options.skip_capture = decision.open == OpenAs::Window;
            return self.settle_planned_link(url, plan, batch, origin, options);
        }
        let routed_source = source.clone();
        let link = url.clone();
        self.decide_link_then(link, routed_source, move |me, verdict| {
            let state = me.store.snapshot();
            options.fixed_window = matches!(
                &verdict,
                Some(crate::control_decide::LinkVerdict::Route {
                    window: Some(_),
                    ..
                })
            );
            let (plan, windowed) = match verdict {
                Some(crate::control_decide::LinkVerdict::Drop) => {
                    return me.settle_link(batch, None);
                }
                Some(crate::control_decide::LinkVerdict::Route {
                    profile,
                    open,
                    window,
                }) => (
                    crate::control_decide::plan_routed(&state, profile, open, window, &url, batch),
                    open == Some(OpenAs::Window),
                ),
                None => (
                    plan_link(&state, &url, &source, batch, front_incognito.as_ref()),
                    state.route_link(&url, &source).open == OpenAs::Window,
                ),
            };
            options.skip_capture = windowed;
            me.settle_planned_link(url, plan, batch, origin, options);
        });
    }

    fn settle_planned_link(
        &self,
        url: String,
        plan: LinkPlan,
        batch: Batch,
        origin: LinkOrigin,
        options: LinkOptions,
    ) {
        self.settle_link(
            batch,
            Some(Box::new(
                move |me: &AppCoordinator, opened: &crate::links::BatchOpened| {
                    me.open_planned_link(url, plan, batch, origin, opened, options)
                },
            )),
        );
    }

    pub(crate) fn activate_link_tab(&self, target: crate::links::LinkTab) -> bool {
        let tab = target.tab.clone();
        if tab != target.page {
            return self.hands_off_pin(&tab, Some(target));
        }
        if self.dispatch_action(Action::ActivateTab { tab }).is_err() {
            return false;
        }
        self.finish_link_activation(&target)
    }

    pub(crate) fn finish_link_activation(&self, target: &crate::links::LinkTab) -> bool {
        let window = target.window.clone();
        let state = self.store.snapshot();
        let Some(page) = state
            .active_tab(window.as_str())
            .filter(|page| page.id == target.page && target.matches(page))
        else {
            return false;
        };
        if let Some(input) = target.anchor(page) {
            let navigate = Action::Navigate {
                tab: page.id.clone(),
                input: input.clone(),
            };
            let result = if self.engine_tab(&page.id).is_some() && self.engine().is_some() {
                if !self.load_into_tab(&page.id, &input) {
                    return false;
                }
                self.store.dispatch(navigate)
            } else {
                crate::control_decide::passing_gate(|| self.dispatch_action(navigate))
            };
            if result.is_err() {
                return false;
            }
        }
        self.focus_existing_link_window(window, target.activation.clone());
        ardia_telemetry::counts::count("links_switched_to_existing_tab");
        true
    }

    pub(crate) fn focus_existing_link_window(
        &self,
        window: ardia_state::WindowId,
        activation: LinkActivation,
    ) {
        self.dispatch_quietly(Action::FocusWindow {
            window: window.clone(),
        });
        self.focus_link_window(window, activation, false);
    }

    pub(crate) fn open_planned_link(
        &self,
        url: String,
        plan: LinkPlan,
        batch: Batch,
        origin: LinkOrigin,
        opened: &crate::links::BatchOpened,
        options: LinkOptions,
    ) {
        let state = self.store.snapshot();
        let private_window = match &plan {
            LinkPlan::NewTab {
                window, profile, ..
            } if profile.is_incognito() => Some(window.clone()),
            _ => None,
        };
        let Some(plan) = crate::links::revalidated(&state, plan, opened) else {
            log::info!("dropped a link for a private window whose profile is gone");
            return;
        };
        let opened = opened.clone();
        if !options.skip_capture
            && self.capture_external_link(&url, &plan, batch, &origin, &opened, &options)
        {
            return;
        }
        if origin.activation != LinkActivation::Background
            && let LinkPlan::NewTab {
                window,
                profile,
                group,
            } = &plan
            && let Some(mut target) = crate::links::existing_tab(
                &self.store.snapshot(),
                window,
                profile,
                &url,
                None,
                None,
                LinkOptions {
                    group: group.clone(),
                    ..options
                },
            )
        {
            target.activation = origin.activation.clone();
            target.batch = Some(batch);
            target.opened = Some(opened.clone());
            if self.activate_link_tab(target) {
                return;
            }
        }
        self.create_planned_link(url, plan, &opened, private_window, origin);
    }

    pub(crate) fn create_planned_link(
        &self,
        url: String,
        plan: LinkPlan,
        opened: &crate::links::BatchOpened,
        private_window: Option<ardia_state::WindowId>,
        origin: LinkOrigin,
    ) {
        let state = self.store.snapshot();
        match plan {
            LinkPlan::NewTab {
                window,
                profile,
                group,
            } => {
                let previous = group
                    .is_none()
                    .then(|| opened.last(&window, &profile))
                    .flatten();
                let batch_index = previous.as_ref().map_or(0, |(_, count)| *count);
                let index = group
                    .is_none()
                    .then(|| crate::links::app_link_index(&state, &window, &profile, batch_index))
                    .flatten();
                let after = previous.filter(|_| index.is_none()).map(|(tab, _)| tab);
                let outcome = self.dispatch_quietly(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some(url),
                        background: origin.activation == LinkActivation::Background,
                        profile: Some(profile.clone()),
                        index,
                        after,
                        ..ardia_state::NewTab::default()
                    },
                });
                let tab = outcome.and_then(|o| o.tab);
                let opened_tab = tab.is_some();
                if opened_tab && private_window.is_some() {
                    ardia_telemetry::counts::count("external_links_front_incognito");
                }
                if let Some(tab) = tab.as_ref()
                    && group.is_none()
                    && !self.store.snapshot().in_pinned_container(tab.as_str())
                {
                    opened.remember(window.clone(), profile, tab.clone());
                }
                if let (Some(group), Some(tab)) = (group, tab)
                    && self
                        .dispatch_quietly(Action::AddToGroup {
                            group,
                            tabs: vec![tab],
                        })
                        .is_some()
                {
                    ardia_telemetry::counts::count("air_traffic_group_links");
                }
                if opened_tab && origin.activation != LinkActivation::Background {
                    self.focus_existing_link_window(window, origin.activation);
                }
            }
            LinkPlan::NewWindow { kind, profile } => {
                let outcome =
                    self.dispatch_quietly(if origin.activation == LinkActivation::Background {
                        Action::OpenBackgroundWindow {
                            kind,
                            profile: profile.clone(),
                            url,
                        }
                    } else {
                        Action::OpenWindow {
                            kind,
                            profile: Some(profile.clone()),
                            url: Some(url),
                            frame: None,
                        }
                    });
                if let Some(outcome) = outcome {
                    if kind == WindowKind::Main
                        && let Some(window) = outcome.window.as_ref()
                        && let Some(tab) = outcome.tab.as_ref()
                    {
                        opened.remember(window.clone(), profile, tab.clone());
                    }
                    if kind == WindowKind::Incognito
                        && let Some(closed) = private_window
                        && let Some(window) = outcome.window.as_ref()
                        && let Some(tab) = outcome.tab.as_ref()
                    {
                        ardia_telemetry::counts::count("external_links_front_incognito");
                        opened.replaced(closed, window.clone());
                        if let Some(private) = self
                            .store
                            .snapshot()
                            .windows
                            .get(window)
                            .map(|w| w.profile_id.clone())
                        {
                            opened.remember(window.clone(), private, tab.clone());
                        }
                    }
                    if let Some(window) = outcome.window {
                        if kind == WindowKind::LittleArdia {
                            crate::little_handoff::link_opened(&window, origin.return_to);
                        }
                        self.focus_link_window(window, origin.activation, true);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    fn focus_link_window(
        &self,
        window: ardia_state::WindowId,
        activation: LinkActivation,
        new_window: bool,
    ) {
        if self.config.background {
            return;
        }
        match activation {
            LinkActivation::Token(token) => {
                self.effect(ShellEffect::FocusWindowWithToken { window, token })
            }
            LinkActivation::Normal if !new_window => {
                self.effect(ShellEffect::FocusWindow { window })
            }
            _ => {}
        }
    }

    pub(super) fn note_leaving_new_tab(&self, tab: &TabId) {
        let from_new_tab = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| t.url.is_empty());
        let mut bridge = self.bridge.lock();
        let runtime = bridge.runtime_mut(tab);
        let shown = runtime.new_tab_shown.take().is_some();
        runtime.back_to_new_tab |= from_new_tab || shown;
    }

    pub(super) fn show_new_tab_behind(&self, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        let mut bridge = self.bridge.lock();
        let Some(runtime) = bridge.tab_runtime.get_mut(tab) else {
            return false;
        };
        if listed.live.can_go_back
            || listed.url.is_empty()
            || runtime.new_tab_shown.is_some()
            || !runtime.back_to_new_tab
        {
            return false;
        }
        runtime.new_tab_shown = Some((
            listed.url.clone(),
            listed.title.clone(),
            listed.favicon.clone(),
        ));
        drop(bridge);
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(String::new()),
                title: Some(String::new()),
                favicon: Some(None),
                ..PageUpdate::default()
            },
        });
        true
    }

    pub(super) fn hide_new_tab(&self, tab: &TabId) -> bool {
        let Some((url, title, favicon)) = self
            .bridge
            .lock()
            .tab_runtime
            .get_mut(tab)
            .and_then(|runtime| runtime.new_tab_shown.take())
        else {
            return false;
        };
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(url),
                title: Some(title),
                favicon: Some(favicon),
                ..PageUpdate::default()
            },
        });
        true
    }
}
