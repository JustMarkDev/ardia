use super::site_data::{HOP_WINDOW_MS, add_hop, now_ms, save_soon, webkit_time_recorded};
use super::*;

#[derive(Default)]
pub(crate) struct SiteVisits {
    trail: ardia_engine::recent::Ring<(String, f64), 3>,
    chromium_address: Option<String>,
}

impl SiteVisits {
    fn record(&mut self, site: String, now: f64) -> Option<(String, String)> {
        if self.trail.back().is_none_or(|(last, _)| *last != site) {
            self.trail.push((site, now));
        }
        let (a, at) = self.trail.front()?;
        let (b, _) = self.trail.get(1)?;
        let (c, _) = self.trail.get(2)?;
        (a == c && b != c && now - at < HOP_WINDOW_MS).then(|| (c.clone(), b.clone()))
    }
}

impl AppCoordinator {
    pub(in crate::webkit) fn has_webkit_source(&self, profile: &str, site: &str) -> bool {
        let data_dir = self.config().data_dir.clone();
        if webkit_time_recorded(data_dir.as_deref(), profile, site)
            || self.open_in(profile, site, PageEngine::Webkit)
        {
            return true;
        }
        let parents = with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .get(profile)
                .into_iter()
                .flat_map(|p| &p.sites)
                .filter(|(_, entry)| {
                    entry.at.get(PageEngine::Webkit).is_some()
                        && entry.hops.iter().any(|hop| hop == site)
                })
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        });
        parents
            .iter()
            .any(|name| self.open_in(profile, name, PageEngine::Webkit))
    }

    pub(crate) fn note_site_visit(&self, tab: &TabId, engine: PageEngine, url: &str) {
        if !self.carries_site_data() {
            return;
        }
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if listed.is_incognito() {
            return;
        }
        let Some(origin) = web_origin(url) else {
            return;
        };
        let host = host_of_origin(&origin);
        let learn = self.learn_domains(vec![host.clone()]);
        let profile = state.engine_profile(&listed.profile_id);
        let binding =
            WebKitStoreBinding::new(self, profile.clone(), Some(listed.profile_id.clone()));
        let tab = tab.clone();
        let me = self.weak();
        self.spawn_under(token(), async move {
            learn.await;
            let Some(me) = me.upgrade() else { return };
            let state = me.store().snapshot();
            if !me.carries_site_data()
                || !binding.is_current(&me)
                || !state.tab(tab.as_str()).is_some_and(|listed| {
                    !listed.is_incognito() && Some(&listed.profile_id) == binding.owner_id()
                })
            {
                return;
            }
            let site = site_of_host(&host);
            let now = now_ms();
            let data_dir = me.config().data_dir.clone();
            let mut changed = with_ledger(data_dir.as_deref(), |ledger| {
                touch(ledger, &profile, &site, engine, now, Some(&origin))
            });
            let hop = me
                .bridge
                .lock()
                .runtime_mut(&tab)
                .site_visits
                .get_or_insert_default()
                .record(site, now);
            if let Some((site, hop)) = hop {
                changed |= with_ledger(data_dir.as_deref(), |ledger| {
                    (engine == PageEngine::Webkit
                        || site_uses_webkit(&state.settings, ledger, &profile, &site, &origin))
                        && add_hop(ledger, &profile, &site, &hop)
                });
            }
            if changed {
                save_soon();
            }
        });
    }

    pub(crate) fn note_webkit_page_settled(
        &self,
        tab: &TabId,
        url: &str,
        committed: &str,
        loading: bool,
    ) {
        if loading || url != committed || !self.carries_site_data_in_background() {
            return;
        }
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if listed.is_incognito() {
            return;
        }
        let Some(origin) = web_origin(url) else {
            return;
        };
        let profile = state.engine_profile(&listed.profile_id);
        let binding =
            WebKitStoreBinding::new(self, profile.clone(), Some(listed.profile_id.clone()));
        let needs_restore = !self
            .bridge
            .lock()
            .webkit
            .committed_sites
            .is_checked(&profile, &origin);
        log::trace!("{tab} settled on {origin} in {profile:?}");
        self.watch_webkit_cookies(&profile);
        let host = host_of_origin(&origin);
        let learn = self.learn_domains(vec![host.clone()]);
        let me = self.weak();
        self.spawn_under(token(), async move {
            learn.await;
            let site = site_of_host(&host);
            if let Some(me) = me.upgrade()
                && !site.is_empty()
            {
                if !me.carries_site_data_in_background() || !binding.is_current(&me) {
                    return;
                }
                if with_ledger(me.config().data_dir.as_deref(), |ledger| {
                    touch(
                        ledger,
                        &profile,
                        &site,
                        PageEngine::Webkit,
                        site_data::now_ms(),
                        Some(&origin),
                    )
                }) {
                    site_data::save_soon();
                }
                let to = if needs_restore {
                    PageEngine::Webkit
                } else {
                    PageEngine::Chromium
                };
                me.carry_soon(&profile, &site, to, SETTLE_PUSH);
            }
        });
    }

    pub(crate) fn note_chromium_address(&self, tab: &TabId, url: &str) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if listed.is_incognito() || !self.carries_site_data_in_background() {
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            let visits = bridge.runtime_mut(tab).site_visits.get_or_insert_default();
            if visits.chromium_address.as_deref() == Some(url) {
                return;
            }
            visits.chromium_address = Some(url.to_owned());
        }
        let Some(origin) = web_origin(url) else {
            return;
        };
        let profile = state.engine_profile(&listed.profile_id);
        let data_dir = self.config().data_dir.clone();
        let binding =
            WebKitStoreBinding::new(self, profile.clone(), Some(listed.profile_id.clone()));
        let host = host_of_origin(&origin);
        let learn = self.learn_domains(vec![host.clone()]);
        let me = self.weak();
        self.spawn_under(token(), async move {
            learn.await;
            let site = site_of_host(&host);
            if let Some(me) = me.upgrade()
                && !site.is_empty()
            {
                if !binding.is_current(&me) {
                    return;
                }
                let state = me.store().snapshot();
                if with_ledger(data_dir.as_deref(), |ledger| {
                    site_uses_webkit(&state.settings, ledger, &profile, &site, &origin)
                }) || me.open_in(&profile, &site, PageEngine::Webkit)
                {
                    me.carry_soon(&profile, &site, PageEngine::Webkit, SETTLE_PUSH);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_visits_keep_the_last_three_distinct_stops() {
        let mut visits = SiteVisits::default();
        for index in 0..100 {
            assert!(visits.record(index.to_string(), index as f64).is_none());
            assert!(visits.trail.len() <= 3);
        }
        assert!(visits.record("99".into(), 100.).is_none());
        assert_eq!(
            visits.record("98".into(), 101.),
            Some(("98".into(), "99".into()))
        );
    }
}
