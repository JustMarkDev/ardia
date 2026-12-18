use std::collections::{HashMap, HashSet};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::*;

#[derive(Clone, Debug, PartialEq)]
pub struct WorkerNote {
    pub profile: String,
    pub origin: String,
    pub title: String,
    pub body: String,
    pub tag: String,
    pub silent: bool,
}

pub const WORKERS_KEPT: usize = 200;

pub fn shared_policy(
    decisions: &HashMap<String, HashMap<String, bool>>,
    origin: &str,
    profiles: &HashSet<String>,
) -> Option<bool> {
    let mut everyone: HashSet<&String> = profiles.iter().collect();
    everyone.extend(decisions.keys());
    let answers: Vec<Option<bool>> = everyone
        .into_iter()
        .map(|profile| decisions.get(profile).and_then(|d| d.get(origin)).copied())
        .collect();
    if !answers.iter().any(Option::is_some) {
        return None;
    }
    Some(answers.iter().all(|a| *a == Some(true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_policy_needs_every_profile_to_allow() {
        let mut decisions: HashMap<String, HashMap<String, bool>> = HashMap::new();
        let profiles: HashSet<String> = ["", "p-1"].iter().map(|p| (*p).to_owned()).collect();
        assert_eq!(shared_policy(&decisions, "https://a.com", &profiles), None);
        decisions
            .entry(String::new())
            .or_default()
            .insert("https://a.com".into(), true);
        assert_eq!(
            shared_policy(&decisions, "https://a.com", &profiles),
            Some(false)
        );
        decisions
            .entry("p-1".into())
            .or_default()
            .insert("https://a.com".into(), true);
        assert_eq!(
            shared_policy(&decisions, "https://a.com", &profiles),
            Some(true)
        );
    }
}
