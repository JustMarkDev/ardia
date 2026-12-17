use super::*;

pub(super) struct EngineAdoption {
    pub(super) source: String,
    pub(super) engines: Vec<(bool, Option<ImportedSearchEngine>)>,
    pub(super) first_setup: bool,
}

impl AppCoordinator {
    pub(super) fn adopt_imported_engine(
        &self,
        adoption: EngineAdoption,
        consent: Option<&ardia_telemetry::Consent>,
    ) -> Option<ardia_ui::host_data::EngineNotice> {
        let EngineAdoption {
            source,
            engines,
            first_setup,
        } = adoption;
        if engines.is_empty() {
            return None;
        }
        let engine = engines
            .iter()
            .find(|(default, _)| *default)
            .or_else(|| engines.first())
            .and_then(|(_, engine)| engine.clone());
        let (outcome, notice, changed) = self.adopt_engine(engine, first_setup);
        let mut props = serde_json::Map::new();
        props.insert("source".into(), json!(source));
        props.insert("outcome".into(), json!(outcome));
        props.insert("changed".into(), json!(changed));
        props.insert(
            "offered".into(),
            json!(notice.as_ref().is_some_and(|n| n.offered)),
        );
        ardia_telemetry::capture_for("search_engine_import", props, consent);
        notice
    }

    fn search_engine_synced_in(&self) -> bool {
        let engine = self.bridge.lock().sync_engine.clone();
        engine.is_some_and(|engine| engine.published().search_engine_synced)
    }

    fn adopt_engine(
        &self,
        engine: Option<ImportedSearchEngine>,
        first_setup: bool,
    ) -> (
        &'static str,
        Option<ardia_ui::host_data::EngineNotice>,
        bool,
    ) {
        use ardia_state::omnibox::engines::{all_engines, built_in_engines, engine_by_id};
        use ardia_ui::host_data::{EngineChoice, EngineNotice};
        let Some(engine) = engine else {
            return ("source_default", None, false);
        };
        let state = self.store.snapshot();
        let settings = &state.settings;
        let listed = all_engines(
            &settings.custom_search_engines,
            &settings.extension_search_engines,
            &settings.custom_search_url,
        );
        let Some(found) =
            crate::import_readers::chromium_search_engine::match_engine(&engine, &listed)
        else {
            return ("unusable", None, false);
        };
        let outcome = match &found {
            EngineMatch::Known(id) if built_in_engines().iter().any(|e| &e.id == id) => "built_in",
            _ => "custom",
        };
        if settings
            .extension_search_engines
            .iter()
            .any(|e| e.is_default)
        {
            return (outcome, None, false);
        }
        let same = matches!(&found, EngineMatch::Known(id) if *id == settings.search_engine);
        let chosen = state.settings_meta.chosen_here("searchEngine")
            || settings.search_engine != ardia_state::settings::Settings::default().search_engine
            || self.search_engine_synced_in();
        if chosen && !first_setup {
            let (name, choice) = match &found {
                EngineMatch::Known(id) => {
                    let known = engine_by_id(&listed, id);
                    let choice = if settings.custom_search_engines.iter().any(|e| &e.id == id) {
                        EngineChoice::Custom {
                            name: known.name.clone(),
                            keyword: known.keyword.clone(),
                            url: known.url.clone(),
                        }
                    } else {
                        EngineChoice::Known(id.clone())
                    };
                    (known.name, choice)
                }
                EngineMatch::Custom { name, keyword, url } => (
                    name.clone(),
                    EngineChoice::Custom {
                        name: name.clone(),
                        keyword: keyword.clone(),
                        url: url.clone(),
                    },
                ),
            };
            let notice = (!same).then_some(EngineNotice {
                name,
                offered: true,
                failure: None,
                choice,
            });
            return (outcome, notice, false);
        }
        let Some(id) = self.engine_id_for(&found) else {
            return ("unusable", None, false);
        };
        self.infer_search_engine(&id);
        let now = self.store.snapshot();
        let name = engine_by_id(
            &all_engines(
                &now.settings.custom_search_engines,
                &now.settings.extension_search_engines,
                &now.settings.custom_search_url,
            ),
            &id,
        )
        .name;
        let notice = (!same).then_some(EngineNotice {
            name,
            offered: false,
            failure: None,
            choice: EngineChoice::Known(id),
        });
        (outcome, notice, !same)
    }

    fn engine_id_for(&self, found: &EngineMatch) -> Option<String> {
        let EngineMatch::Custom { name, keyword, url } = found else {
            let EngineMatch::Known(id) = found else {
                return None;
            };
            return Some(id.clone());
        };
        let settings = self.store.snapshot().settings.clone();
        let offered =
            ardia_ui::import::engine_offer::offered_custom_engine(&settings, name, keyword, url)
                .ok()?;
        if let Some(patch) = offered.added {
            self.dispatch_quietly(ardia_state::Action::UpdateSettings {
                patch,
                from_sync: false,
            })?;
        }
        Some(offered.id)
    }

    fn infer_search_engine(&self, id: &str) {
        let state = self.store.snapshot();
        let mut next = (*state).clone();
        let mut settings = (*next.settings).clone();
        let mut meta = (*next.settings_meta).clone();
        settings.apply(
            &mut meta,
            &ardia_state::settings::SettingsPatch::new().set("searchEngine", id),
            false,
            true,
        );
        next.settings = Arc::new(settings);
        next.settings_meta = Arc::new(meta);
        self.store.replace(next);
    }
}
