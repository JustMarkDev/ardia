use std::sync::Arc;

use ardia_state::omnibox::SuggestRequest;
use ardia_state::omnibox::providers::{PluginProvider, ProviderRow};
use ardia_state::{BrowserState, ProfileId, WindowId};
use futures::FutureExt as _;
use gpui::{Context, Window};

use crate::host::UiHost;
use crate::omnibox::hero::{HOOK_PROVIDER_PREFIX, PROVIDER_DEADLINE_MS};
use crate::omnibox::{
    ActiveProvider, CommandPanel, ProviderAnswer, ProviderQuery, active_providers,
};

pub const REMOTE_DEBOUNCE_MS: u64 = 120;

pub fn discover_providers(
    host: &dyn UiHost,
    state: &BrowserState,
    window: &WindowId,
) -> Vec<ActiveProvider> {
    let plugins: Vec<PluginProvider> = if crate::pages::links::private_window(state, window) {
        Vec::new()
    } else {
        host.hook_omnibox_providers()
    };
    active_providers(state, window, &plugins, &|key| {
        host.automation_approved(key)
    })
}

pub fn window_profile(state: &BrowserState, window: &WindowId) -> ProfileId {
    state
        .window(window.as_str())
        .map(|w| w.profile_id.clone())
        .unwrap_or_else(|| state.last_active_profile())
}

pub struct RemoteAsk {
    pub profile: ProfileId,
    pub request: SuggestRequest,
    pub key: String,
    pub round: u64,
}

impl CommandPanel {
    pub(crate) fn begin_remote(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
    ) -> Option<RemoteAsk> {
        self.cancel_remote();
        let (profile, request, key) = self.remote_request(state, window)?;
        Some(RemoteAsk {
            profile,
            request,
            key,
            round: self.remote_round,
        })
    }

    pub(super) fn cancel_remote(&mut self) {
        self.remote_round = self.remote_round.wrapping_add(1);
        self.remote_task = None;
    }
}

pub fn query_engine<V: 'static>(
    host: &Arc<dyn UiHost>,
    state: &BrowserState,
    window_id: &WindowId,
    panel: &mut CommandPanel,
    window: &mut Window,
    cx: &mut Context<V>,
    deliver: impl FnOnce(&mut V, &RemoteAsk, Option<&str>, &mut Context<V>) + 'static,
) {
    let Some(ask) = panel.begin_remote(state, window_id) else {
        return;
    };
    let host = Arc::clone(host);
    let task = cx.spawn_in(window, async move |view, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(REMOTE_DEBOUNCE_MS))
            .await;
        let body = host
            .search_suggestions(ask.profile.clone(), ask.request.clone())
            .await
            .ok()
            .flatten();
        let _ = view.update(cx, |view, cx| deliver(view, &ask, body.as_deref(), cx));
    });
    panel.remote_task = Some(task);
}

pub fn query_providers<V: 'static>(
    host: &Arc<dyn UiHost>,
    profile: ProfileId,
    panel: &mut CommandPanel,
    window: &mut Window,
    cx: &mut Context<V>,
    deliver: impl Fn(&mut V, ProviderAnswer, &mut Window, &mut Context<V>) + Clone + 'static,
) {
    let round = panel.begin_provider_round();
    for (id, query, ask) in panel.provider_requests() {
        let rows: futures::future::LocalBoxFuture<'static, Option<Vec<ProviderRow>>> = match ask {
            ProviderQuery::Plugin if id.starts_with(HOOK_PROVIDER_PREFIX) => host
                .query_hook_omnibox_provider(&id, &query)
                .map(Result::ok)
                .boxed_local(),
            ProviderQuery::Plugin => continue,
            ProviderQuery::Remote { request, template } => {
                let host = Arc::clone(host);
                let profile = profile.clone();
                let executor = cx.background_executor().clone();
                async move {
                    executor
                        .timer(std::time::Duration::from_millis(REMOTE_DEBOUNCE_MS))
                        .await;
                    let Some(body) = host
                        .search_suggestions(profile, request)
                        .await
                        .ok()
                        .flatten()
                    else {
                        return Some(Vec::new());
                    };
                    let parsed = executor
                        .spawn(async move {
                            serde_json::from_str::<serde_json::Value>(&body)
                                .ok()
                                .map(|value| {
                                    ardia_state::omnibox::providers::parse_provider_reply(
                                        &value,
                                        template.as_deref(),
                                    )
                                })
                                .unwrap_or_default()
                        })
                        .await;
                    Some(parsed)
                }
                .boxed_local()
            }
        };
        let deliver = deliver.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let deadline = std::time::Duration::from_millis(PROVIDER_DEADLINE_MS);
            let timer = cx.background_executor().timer(deadline);
            let answer = futures::future::select(rows, Box::pin(timer)).await;
            if let futures::future::Either::Left((Some(rows), _)) = answer {
                let _ = view.update_in(cx, |view, window, cx| {
                    deliver(
                        view,
                        ProviderAnswer {
                            id,
                            query,
                            rows,
                            round,
                        },
                        window,
                        cx,
                    );
                });
            }
        });
        panel.keep_provider_task(task);
    }
}
