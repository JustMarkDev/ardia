use ardia_engine::{BrowsingDataKind, Services};
use ardia_state::ProfileId;
use ardia_state::actions::Action;
use ardia_ui::ClearBrowsingData;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

pub fn browsing_data_kinds(request: &ClearBrowsingData) -> Vec<BrowsingDataKind> {
    let mut kinds = Vec::new();
    if request.history {
        kinds.push(BrowsingDataKind::History);
    }
    if request.site_data {
        kinds.push(BrowsingDataKind::SiteData);
        kinds.push(BrowsingDataKind::Cache);
    }
    kinds
}

impl AppCoordinator {
    pub(crate) fn forget_history_in_engine(&self, profile: &ProfileId, urls: &[String]) {
        if urls.is_empty() || profile.is_incognito() {
            return;
        }
        let target = self.engine().zip(self.service_profile_dir(profile));
        let reply = target.map(|(engine, profile_dir)| {
            Services::new(engine.as_ref(), &profile_dir)
                .history()
                .delete_urls(urls)
        });
        let me = self.weak();
        self.spawn_under(crate::counted::token(), async move {
            if let Some(reply) = reply
                && let Err(problem) = reply.await
            {
                log::warn!("history pages weren't removed from the engine: {problem}");
            }
            if let Some(me) = me.upgrade() {
                me.post_effect_under(crate::counted::token(), |after_delete| {
                    drop(after_delete.clear_unlisted_icons());
                });
            }
        });
    }

    pub fn clear_container_data_for(
        &self,
        profile: ProfileId,
        container: ardia_state::ContainerId,
    ) -> oneshot::Receiver<bool> {
        let state = self.store().snapshot();
        let owned = state
            .profiles
            .get(&profile)
            .is_some_and(|owner| owner.container(&container).is_some());
        let (answer, reply) = oneshot::channel();
        if !owned {
            let _ = answer.send(false);
            return reply;
        }
        let cleared = self.container_work(
            crate::idle_profiles::ContainerWork::Clear,
            crate::reconcile::canonical_profile_folder(&state, &profile),
            self.engine_profile(&profile),
            container,
        );
        let me = self.weak();
        self.spawn(async move {
            let data_cleared = cleared.await.unwrap_or(false);
            let icons_cleared = Self::unlisted_icons_cleared(me).await;
            let _ = answer.send(data_cleared && icons_cleared);
        });
        reply
    }

    pub fn clear_browsing_data_for(
        &self,
        profile: ProfileId,
        request: ClearBrowsingData,
    ) -> oneshot::Receiver<bool> {
        let (answer, reply) = oneshot::channel();
        let kinds = browsing_data_kinds(&request);
        if kinds.is_empty() {
            let _ = answer.send(false);
            return reply;
        }
        let engine_side = (!profile.is_incognito())
            .then(|| self.engine().zip(self.engine_profile(&profile)))
            .flatten();
        if engine_side.is_none() && !profile.is_incognito() {
            let _ = answer.send(false);
            return reply;
        }
        let carry_profile = self.store().snapshot().engine_profile(&profile);
        let change = self.begin_site_change();
        let holds_carries = request.site_data || request.history;
        let carries_settled =
            holds_carries.then(|| crate::webkit::site_data::begin_site_data_clear(&carry_profile));
        let data_dir = self.config().data_dir.clone();
        struct BrowsingClearGuard {
            data_dir: Option<std::path::PathBuf>,
            profile: Option<String>,
            site_data: bool,
            history: bool,
        }
        impl BrowsingClearGuard {
            fn finish(&mut self, site_data: bool, history: bool) {
                if let Some(profile) = self.profile.take() {
                    crate::webkit::site_data::end_site_data_clear(
                        self.data_dir.as_deref(),
                        &profile,
                        site_data,
                        history,
                    );
                }
            }
        }
        impl Drop for BrowsingClearGuard {
            fn drop(&mut self) {
                self.finish(self.site_data, self.history);
            }
        }
        let mut clear_guard = holds_carries.then(|| BrowsingClearGuard {
            data_dir: data_dir.clone(),
            profile: Some(carry_profile.clone()),
            site_data: false,
            history: false,
        });
        let since = request.since.map(|ms| ms as f64);
        let me = self.weak();
        let consent = crate::counted::token();
        let webkit_profile = self.offers_webkit().then(|| carry_profile.clone());
        self.spawn_under(consent.clone(), async move {
            let _change = change;
            let carries_drained = match carries_settled {
                Some(settled) => settled.await,
                None => true,
            };
            let cleared = engine_side.map(|(engine, engine_profile)| {
                engine.clear_browsing_data(engine_profile, &kinds, since)
            });
            let mut webkit_cleared = true;
            if let Some(webkit_profile) = webkit_profile {
                let (finished, cleared_webkit) = oneshot::channel();
                crate::webkit::page::clear_browsing_data(
                    &webkit_profile,
                    request.history,
                    request.site_data,
                    request.site_data,
                    request.since.map(|ms| ms as f64),
                    Box::new(move |ok| {
                        let _ = finished.send(ok);
                    }),
                );
                webkit_cleared = cleared_webkit.await.unwrap_or(false);
            }
            let held_back = !carries_drained || !webkit_cleared;
            if held_back {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    if carries_drained {
                        "browsing_data_clear_webkit_failures"
                    } else {
                        "browsing_data_clear_carry_timeouts"
                    },
                    1,
                );
            }
            let engine_cleared = match cleared {
                Some(cleared) => Some(
                    cleared
                        .await
                        .inspect_err(|problem| {
                            log::warn!("browsing data wasn't cleared: {problem}")
                        })
                        .is_ok(),
                ),
                None => None,
            };
            if let Some(guard) = clear_guard.as_mut() {
                guard.finish(request.site_data, request.history);
            }
            if request.history
                && engine_cleared != Some(false)
                && let Some(me) = me.upgrade()
            {
                me.dispatch_quietly(Action::ClearHistory {
                    profile,
                    since: request.since,
                    until: request.started_at,
                });
            }
            let icons_cleared = match me.upgrade().map(|me| me.clear_stored_icons()) {
                Some(cleared) => cleared.await.unwrap_or(false),
                None => false,
            };
            let complete = engine_cleared != Some(false) && !held_back && icons_cleared;
            if engine_cleared.is_some() {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    if complete {
                        "browsing_data_clears"
                    } else {
                        "browsing_data_clear_failures"
                    },
                    1,
                );
            }
            let _ = answer.send(complete);
        });
        reply
    }
}
