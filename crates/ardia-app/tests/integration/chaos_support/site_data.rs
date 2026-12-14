use super::{RECENT_WEBKIT_VISIT, WebKitVisits, retain_unchanged_grants};
use crate::webkit::site_data::{
    Base, PageCookie, SourceWins, StorageItems, cookie_fingerprint, cookie_key,
    cookie_reaches_host, domain_of_key, host_of_origin, merge_site_cookies, merge_site_storage,
    storage_fingerprint,
};
use ardia_state::{TabId, model::PageEngine};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
enum VisitState {
    Inactive,
    Provisional,
    ProvisionalRestored,
    SlowRestored,
    CommittedUnchecked,
    ActiveReconciled,
    DepartedDuringRead,
    DepartedBeforeRead,
    DepartedAfterRead,
    GraceExpired,
    Revoked,
    Regranted,
    ReturnedFromAnotherOrigin,
    Cancelled,
}

const STATES: [VisitState; 14] = [
    VisitState::Inactive,
    VisitState::Provisional,
    VisitState::ProvisionalRestored,
    VisitState::SlowRestored,
    VisitState::CommittedUnchecked,
    VisitState::ActiveReconciled,
    VisitState::DepartedDuringRead,
    VisitState::DepartedBeforeRead,
    VisitState::DepartedAfterRead,
    VisitState::GraceExpired,
    VisitState::Revoked,
    VisitState::Regranted,
    VisitState::ReturnedFromAnotherOrigin,
    VisitState::Cancelled,
];

#[test]
fn site_data_carry_transition_matrix() {
    let profile = "contract";
    let origin = "https://login.example.test";
    let host = host_of_origin(origin);
    let tab = TabId::from("contract");
    let visit = (profile.into(), origin.into());
    let now = Instant::now();
    let after_grace = now + RECENT_WEBKIT_VISIT + Duration::from_millis(1);
    let cookie = PageCookie {
        name: "session".into(),
        value: "signed-in".into(),
        domain: host,
        path: "/".into(),
        session: true,
        ..PageCookie::default()
    };
    let key = cookie_key(&cookie);
    let cookie_base = Base::from([(key.clone(), cookie_fingerprint(&cookie))]);
    let storage: StorageItems = vec![("auth".into(), "signed-in".into())];
    let storage_base = Base::from([("auth".into(), storage_fingerprint("signed-in"))]);
    for state in STATES {
        for to in [PageEngine::Chromium, PageEngine::Webkit] {
            for source_wins in [false, true] {
                let mut visits = WebKitVisits::default();
                let mut time = now;
                let record = |visits: &mut WebKitVisits, when| {
                    let revision = visits.revision(profile);
                    visits.record_checked(profile, vec![origin.into()], revision, when);
                };
                let mut stale = None;
                match state {
                    VisitState::Inactive => {}
                    VisitState::Provisional
                    | VisitState::ProvisionalRestored
                    | VisitState::SlowRestored
                    | VisitState::CommittedUnchecked
                    | VisitState::Cancelled => {
                        visits.begin_load(Some(&tab), profile, origin, now);
                        if matches!(
                            state,
                            VisitState::ProvisionalRestored
                                | VisitState::SlowRestored
                                | VisitState::Cancelled
                        ) {
                            record(&mut visits, now);
                        }
                        match state {
                            VisitState::SlowRestored => {
                                time = after_grace;
                                visits.finish_load(&TabId::from("unrelated"), time);
                            }
                            VisitState::CommittedUnchecked => {
                                visits.note(&tab, Some(visit.clone()), now)
                            }
                            VisitState::Cancelled => visits.finish_load(&tab, now),
                            _ => {}
                        }
                    }
                    VisitState::ActiveReconciled
                    | VisitState::DepartedBeforeRead
                    | VisitState::DepartedDuringRead
                    | VisitState::DepartedAfterRead
                    | VisitState::GraceExpired
                    | VisitState::Revoked
                    | VisitState::Regranted
                    | VisitState::ReturnedFromAnotherOrigin => {
                        visits.note(&tab, Some(visit.clone()), now);
                        record(&mut visits, now);
                        if !matches!(state, VisitState::ActiveReconciled) {
                            if !matches!(state, VisitState::DepartedBeforeRead) {
                                stale = Some(visits.active_origins(profile));
                            }
                            let next = matches!(state, VisitState::ReturnedFromAnotherOrigin)
                                .then(|| (profile.into(), format!("{origin}:8443")));
                            visits.note(&tab, next, now);
                        }
                        if matches!(state, VisitState::GraceExpired) {
                            time = after_grace;
                        }
                        if matches!(state, VisitState::Revoked | VisitState::Regranted) {
                            visits.begin_load(Some(&tab), profile, origin, now);
                            visits.note(&tab, Some(visit.clone()), now);
                            visits.record_checked(profile, vec![origin.into()], 0, now);
                        }
                        if matches!(state, VisitState::ReturnedFromAnotherOrigin) {
                            visits.note(&tab, Some(visit.clone()), now);
                        }
                        if matches!(
                            state,
                            VisitState::Regranted | VisitState::ReturnedFromAnotherOrigin
                        ) {
                            record(&mut visits, now);
                        }
                    }
                }
                let current = visits.origins(profile, time);
                let mut grants = stale.unwrap_or_else(|| visits.active_origins(profile));
                if !matches!(
                    state,
                    VisitState::DepartedAfterRead | VisitState::GraceExpired
                ) {
                    retain_unchanged_grants(&mut grants, &visits.active_origins(profile));
                }
                retain_unchanged_grants(&mut grants, &current);
                let chromium = std::slice::from_ref(&cookie);
                let empty = Vec::new();
                let (source_cookies, dest_cookies, source_storage, dest_storage) = match to {
                    PageEngine::Chromium => (&[][..], chromium, &empty, &storage),
                    PageEngine::Webkit => (chromium, &[][..], &storage, &empty),
                };
                let cookies = merge_site_cookies(
                    source_cookies,
                    dest_cookies,
                    &cookie_base,
                    &mut Default::default(),
                    1.0,
                    SourceWins::when_one_side_missing(source_wins),
                    to,
                    |key| {
                        grants.keys().any(|origin| {
                            cookie_reaches_host(domain_of_key(key), &host_of_origin(origin))
                        })
                    },
                );
                let local = merge_site_storage(
                    source_storage,
                    dest_storage,
                    &storage_base,
                    source_wins,
                    to,
                    grants.contains_key(origin),
                );

                let context = format!("{state:?} toward {to:?}, source wins {source_wins}");
                let signed_out = matches!(
                    state,
                    VisitState::ActiveReconciled | VisitState::DepartedAfterRead
                );
                if to == PageEngine::Chromium && signed_out {
                    assert_eq!(cookies.drop, [(key.clone(), cookie.clone())], "{context}");
                    assert_eq!(local.drop, storage, "{context}");
                    assert!(
                        cookies.base.is_empty() && local.base.is_empty(),
                        "{context}"
                    );
                } else {
                    assert!(
                        cookies.drop.is_empty() && local.drop.is_empty(),
                        "{context}"
                    );
                    assert_eq!(cookies.base, cookie_base, "{context}");
                    assert_eq!(local.base, storage_base, "{context}");
                    if to == PageEngine::Webkit && !signed_out {
                        assert_eq!(cookies.put, [(key.clone(), cookie.clone())], "{context}");
                        assert_eq!(local.put, storage, "{context}");
                    }
                }

                if matches!(
                    state,
                    VisitState::DepartedBeforeRead | VisitState::DepartedDuringRead
                ) && to == PageEngine::Chromium
                {
                    let grace_as_authority = merge_site_storage(
                        &empty,
                        &storage,
                        &storage_base,
                        true,
                        to,
                        current.contains_key(origin),
                    );
                    assert_eq!(grace_as_authority.drop, storage, "{context}");
                }

                if matches!(state, VisitState::Regranted) {
                    let mut new_read = visits.active_origins(profile);
                    retain_unchanged_grants(&mut new_read, &current);
                    assert!(
                        new_read.contains_key(origin),
                        "{context}: fresh reconciled read lost authority"
                    );
                    assert!(
                        !grants.contains_key(origin),
                        "{context}: stale read regained authority"
                    );
                    if to == PageEngine::Chromium {
                        let trusting_a_stale_read =
                            merge_site_storage(&empty, &storage, &storage_base, true, to, true);
                        assert_eq!(trusting_a_stale_read.drop, storage, "{context}");
                    }
                }
            }
        }
    }
}
