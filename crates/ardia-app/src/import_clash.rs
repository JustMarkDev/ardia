use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::{BrowserState, ProfileId, WindowId};
use ardia_ui::host_data::ImportPlan;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;
use crate::import_run::ReadProfile;

pub const CLASH_TITLE: &str = "Import as new profile?";
pub const CLASH_MESSAGE: &str = "Import this data as a new profile to avoid data loss. If you replace a profile, your passwords, cookies, and payment info will be replaced, while your bookmarks and history will be combined.";
pub const CLASH_NEW: &str = "Import as new profile";
pub const CLASH_REPLACE: &str = "Replace this profile";

thread_local! {
    static REPLACING: RefCell<HashMap<String, ProfileId>> = RefCell::new(HashMap::new());
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn other_profile_named(state: &BrowserState, name: &str, skipped: &ProfileId) -> Option<ProfileId> {
    let wanted = key(name);
    state
        .profile_order
        .iter()
        .filter(|id| *id != skipped)
        .find(|id| {
            state
                .profile(id.as_str())
                .is_some_and(|p| key(&p.name) == wanted)
        })
        .cloned()
}

fn space_name(name: &str) -> String {
    if name.trim().is_empty() {
        "Space".to_owned()
    } else {
        name.to_owned()
    }
}

pub fn destination_names(zen: bool, read: &[ReadProfile]) -> Vec<String> {
    let mut names = Vec::new();
    for profile in read {
        let mut placed = false;
        if let Some(Ok(spaces)) = &profile.spaces {
            let favorites = match &profile.favorites {
                Some(Ok(tabs)) => tabs.clone(),
                _ => Vec::new(),
            };
            let planned = crate::import_apply::plan_sidebar(
                zen,
                spaces.clone(),
                favorites,
                profile.separate_essentials,
                &profile.every_container,
            );
            names.extend(planned.spaces.iter().map(|p| space_name(&p.space.name)));
            placed = planned
                .spaces
                .iter()
                .any(|p| p.partition == planned.data_partition);
        }
        if !placed {
            names.push(space_name(&profile.name));
        }
        if let Some((spaces, primary)) = &profile.dia_spaces {
            let primary = primary
                .clone()
                .or_else(|| spaces.first().map(|s| s.id.clone()));
            names.extend(
                spaces
                    .iter()
                    .filter(|s| Some(&s.id) != primary.as_ref())
                    .map(|s| space_name(&s.name)),
            );
        }
    }
    names
}

pub fn clashes(
    state: &BrowserState,
    names: &[String],
    filled_first: &ProfileId,
) -> Vec<(String, ProfileId)> {
    let mut asked: Vec<(String, ProfileId)> = Vec::new();
    for name in names.iter().skip(1) {
        if asked.iter().any(|(seen, _)| key(seen) == key(name)) {
            continue;
        }
        if let Some(existing) = other_profile_named(state, name, filled_first) {
            asked.push((name.clone(), existing));
        }
    }
    asked
}

fn still_open(state: &BrowserState, target: ProfileId) -> ProfileId {
    if state.profile(target.as_str()).is_some() {
        target
    } else {
        state.last_active_profile()
    }
}

pub fn replacing(state: &BrowserState, name: &str) -> Option<ProfileId> {
    REPLACING
        .with(|r| r.borrow_mut().remove(&key(name)))
        .filter(|id| state.profile(id.as_str()).is_some())
}

fn applying_with<R>(chosen: HashMap<String, ProfileId>, run: impl FnOnce() -> R) -> R {
    let before = REPLACING.with(|r| r.replace(chosen));
    let out = run();
    REPLACING.with(|r| r.replace(before));
    out
}

const CONFIRM_REPLACES: bool = ardia_platform::OsKind::current().is_linux();

impl AppCoordinator {
    fn ask_import_destination(&self) -> oneshot::Receiver<bool> {
        let (confirm, cancel) = if CONFIRM_REPLACES {
            (CLASH_REPLACE, CLASH_NEW)
        } else {
            (CLASH_NEW, CLASH_REPLACE)
        };
        self.ask_in_window_unless_unshown(
            &WindowId::new(ardia_ui::host::SETTINGS_WINDOW_ID),
            ardia_ui::Confirmation {
                title: CLASH_TITLE.into(),
                message: CLASH_MESSAGE.into(),
                confirm: confirm.into(),
                destructive: CONFIRM_REPLACES,
            },
            cancel,
            !CONFIRM_REPLACES,
        )
    }

    pub fn apply_import_after_asking(
        &self,
        run: u64,
        cancel: Arc<AtomicBool>,
        mut plan: ImportPlan,
        read: Result<Vec<ReadProfile>, String>,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        let zen = crate::import::definition(&plan.source_id)
            .is_some_and(|d| d.sidebar == ardia_ui::host_data::ImportSidebar::Zen);
        let state = self.store().snapshot();
        let target = plan
            .target
            .clone()
            .unwrap_or_else(|| state.last_active_profile());
        plan.target = Some(target.clone());
        let asking = read
            .as_ref()
            .map(|read| clashes(&state, &destination_names(zen, read), &target))
            .unwrap_or_default();
        if asking.is_empty() {
            return self.apply_import(run, &cancel, plan, read, consent);
        }
        let me = self.weak();
        self.spawn(async move {
            let mut chosen = HashMap::new();
            for (name, existing) in asking {
                let Some(app) = me.upgrade() else {
                    return;
                };
                let reply = app.ask_import_destination();
                drop(app);
                let replace = reply.await == Ok(CONFIRM_REPLACES);
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "import_profile_clashes_asked",
                    1,
                );
                if replace {
                    ardia_telemetry::counts::add_for(
                        consent.as_ref(),
                        "import_profiles_replaced",
                        1,
                    );
                    chosen.insert(key(&name), existing);
                }
            }
            let Some(app) = me.upgrade() else {
                return;
            };
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let target = still_open(&app.store().snapshot(), target);
            chosen.retain(|_, existing| *existing != target);
            plan.target = Some(target);
            applying_with(chosen, || {
                app.apply_import(run, &cancel, plan, read, consent)
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import_readers::SpaceSuggestion;

    fn read(name: &str) -> ReadProfile {
        ReadProfile {
            name: name.into(),
            ..ReadProfile::default()
        }
    }

    fn space(id: &str, name: &str) -> SpaceSuggestion {
        SpaceSuggestion {
            id: id.into(),
            name: name.into(),
            ..SpaceSuggestion::default()
        }
    }

    #[test]
    fn names_follow_the_order_destinations_are_made_in() {
        let mut arc = read("Arc");
        arc.spaces = Some(Ok(vec![space("a", "Home"), space("b", "")]));
        let mut dia = read("Dia");
        dia.dia_spaces = Some((
            vec![space("p", "Primary"), space("q", "Side")],
            Some("p".into()),
        ));
        assert_eq!(
            destination_names(false, &[arc, read("Person"), dia]),
            vec!["Home", "Space", "Person", "Dia", "Side"]
        );
    }

    fn fresh_state() -> BrowserState {
        BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            ),
            1_795_000_000_000,
        )
    }

    #[test]
    fn only_later_destinations_with_a_taken_name_ask() {
        let state = fresh_state();
        let taken = state
            .profile(state.profile_order[0].as_str())
            .unwrap()
            .name
            .clone();
        let names = vec![
            taken.clone(),
            "Fresh".to_owned(),
            format!("  {} ", taken.to_uppercase()),
            taken,
        ];
        let asked = clashes(&state, &names, &ProfileId::new("elsewhere"));
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].1, state.profile_order[0]);
    }

    #[test]
    fn the_profile_the_import_fills_first_is_never_offered_for_replacing() {
        let state = fresh_state();
        let starter = state.profile_order[0].clone();
        let taken = state.profile(starter.as_str()).unwrap().name.clone();
        let names = vec!["Work".to_owned(), taken];
        assert!(clashes(&state, &names, &starter).is_empty());
    }

    #[test]
    fn a_same_named_profile_behind_the_one_filled_first_is_still_offered() {
        let store = ardia_state::BrowserStore::in_memory(
            fresh_state(),
            ardia_state::ids::IdGen::with_launch("clash"),
        );
        let starter = store.snapshot().profile_order[0].clone();
        let taken = store
            .snapshot()
            .profile(starter.as_str())
            .unwrap()
            .name
            .clone();
        let imported = store
            .dispatch(ardia_state::Action::CreateProfile {
                name: taken.clone(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("a second profile");
        let names = vec!["Work".to_owned(), taken.clone()];
        assert_eq!(
            clashes(&store.snapshot(), &names, &starter),
            vec![(taken, imported)]
        );
    }

    #[test]
    fn a_replaced_profile_takes_in_one_destination_only() {
        let state = fresh_state();
        let starter = state.profile_order[0].clone();
        let chosen = HashMap::from([(key("Personal"), starter.clone())]);
        let found = applying_with(chosen, || {
            (
                replacing(&state, "Personal"),
                replacing(&state, " personal "),
            )
        });
        assert_eq!(found, (Some(starter), None));
    }
}
