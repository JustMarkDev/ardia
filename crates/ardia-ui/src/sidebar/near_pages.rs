use ardia_state::{BrowserState, ProfileId};

use super::model;

fn neighbour_pages(order: &[ProfileId], current: &ProfileId) -> Vec<ProfileId> {
    let Some(index) = order.iter().position(|id| id == current) else {
        return vec![current.clone()];
    };
    order[index.saturating_sub(1)..order.len().min(index + 2)].to_vec()
}

pub(super) fn warm_sections(
    state: &BrowserState,
    window: &str,
    order: &[ProfileId],
    current: &ProfileId,
) {
    for profile in neighbour_pages(order, current) {
        model::shared_sections_for(state, window, Some(&profile));
    }
}

#[cfg(test)]
mod tests {
    use super::neighbour_pages;
    use ardia_state::ProfileId;

    #[test]
    fn a_swipe_keeps_the_pages_beside_the_current_one() {
        let order: Vec<ProfileId> = ["a", "b", "c", "d"].map(ProfileId::new).to_vec();
        let at = |id: &str| neighbour_pages(&order, &ProfileId::new(id));
        assert_eq!(at("a"), order[0..2].to_vec());
        assert_eq!(at("c"), order[1..4].to_vec());
        assert_eq!(at("d"), order[2..4].to_vec());
        assert_eq!(at("gone"), vec![ProfileId::new("gone")]);
    }
}
