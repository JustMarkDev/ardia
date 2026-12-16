use ardia_state::{BrowserState, ProfileId};

use crate::ipc::ControlError;

pub(crate) fn control_profile(
    state: &BrowserState,
    given: &str,
) -> Result<ProfileId, ControlError> {
    let id = ProfileId::new(given);
    let missing = || ControlError::new("no_window", format!("There's no profile {given}."));
    if given.is_empty() {
        return Err(missing());
    }
    if state.profile(given).is_some() {
        return if id.is_incognito() {
            Err(missing())
        } else {
            Ok(id)
        };
    }
    let name = given.to_lowercase();
    let mut matches = state
        .profiles
        .values()
        .filter(|p| !p.id.is_incognito() && p.name.to_lowercase() == name);
    let first = matches.next().ok_or_else(missing)?;
    if let Some(second) = matches.next() {
        return Err(ControlError::new(
            "bad_request",
            format!(
                "Multiple profiles match {given}. Use a profile ID such as {} or {}.",
                first.id.as_str(),
                second.id.as_str()
            ),
        ));
    }
    Ok(first.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_profile_name_requires_a_unique_public_match_and_ids_win() {
        use ardia_state::profiles::Profile;
        use std::sync::Arc;
        let mut state = BrowserState::default();
        let mut add = |id: &str, name: &str| {
            let mut profile = Profile::default_profile();
            profile.id = ProfileId::new(id);
            profile.name = name.to_owned();
            Arc::make_mut(&mut state.profiles).insert(profile.id.clone(), Arc::new(profile));
        };
        add("profile-a", "Office");
        add("profile-b", "Work");
        add("profile-c", "work");
        add("profile-d", "profile-a");
        add("incognito:w-1@profile-a", "Office");
        assert_eq!(
            control_profile(&state, "OFFICE").unwrap().as_str(),
            "profile-a"
        );
        assert_eq!(
            control_profile(&state, "profile-a").unwrap().as_str(),
            "profile-a"
        );
        let error = control_profile(&state, "Work").unwrap_err();
        assert_eq!(error.code, "bad_request");
        assert!(error.message.contains("profile-b") && error.message.contains("profile-c"));
        assert!(control_profile(&state, "incognito:w-1@profile-a").is_err());
        assert!(control_profile(&state, "unknown").is_err());
    }

    #[test]
    fn control_profile_name_may_start_like_a_private_id_but_private_ids_stay_hidden() {
        use ardia_state::profiles::Profile;
        use std::sync::Arc;
        let mut state = BrowserState::default();
        let mut add = |id: &str, name: &str| {
            let mut profile = Profile::default_profile();
            profile.id = ProfileId::new(id);
            profile.name = name.to_owned();
            Arc::make_mut(&mut state.profiles).insert(profile.id.clone(), Arc::new(profile));
        };
        add("profile-a", "Office");
        add("profile-e", "incognito:Work");
        add("profile-f", "incognito:w-1@profile-a");
        add("incognito:w-1@profile-a", "Office");
        for given in ["incognito:Work", "INCOGNITO:Work", "incognito:work"] {
            assert_eq!(
                control_profile(&state, given).unwrap().as_str(),
                "profile-e"
            );
        }
        let private = control_profile(&state, "incognito:w-1@profile-a").unwrap_err();
        assert_eq!(private.code, "no_window");
        assert_eq!(
            private.message,
            "There's no profile incognito:w-1@profile-a."
        );
    }
}
