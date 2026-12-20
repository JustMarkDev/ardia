use crate::TabId;
use std::collections::HashSet;

pub fn held_by(members: &[TabId], moved: &HashSet<&TabId>) -> bool {
    !members.is_empty() && members.iter().all(|t| moved.contains(t))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    Stays,
    Lands { parent: Option<usize> },
}

pub fn carry_plan(covered: &[bool], parents: &[Option<usize>]) -> Vec<Carry> {
    covered
        .iter()
        .zip(parents)
        .map(|(&lands, parent)| {
            if lands {
                Carry::Lands {
                    parent: parent.filter(|&p| covered.get(p).copied().unwrap_or(false)),
                }
            } else {
                Carry::Stays
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_three_group_forest_keeps_its_covered_groups_and_only_landed_parents() {
        let parent_choices = [None, Some(0), Some(1), Some(2), Some(7)];
        for mask in 0u8..8 {
            let covered: Vec<bool> = (0..3).map(|i| mask & (1 << i) != 0).collect();
            for a in parent_choices {
                for b in parent_choices {
                    for c in parent_choices {
                        let parents = [a, b, c];
                        let plan = carry_plan(&covered, &parents);
                        assert_eq!(plan.len(), 3);
                        for (i, landed) in plan.iter().enumerate() {
                            assert_eq!(*landed != Carry::Stays, covered[i]);
                            if let Carry::Lands { parent: Some(p) } = landed {
                                assert!(covered[*p]);
                                assert_eq!(parents[i], Some(*p));
                            }
                            if let (Carry::Lands { parent: None }, Some(p)) = (landed, parents[i]) {
                                assert!(!covered.get(p).copied().unwrap_or(false));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn held_by_needs_every_member_and_at_least_one() {
        let a = TabId::new("a");
        let b = TabId::new("b");
        let moved: HashSet<&TabId> = HashSet::from([&a]);
        assert!(held_by(std::slice::from_ref(&a), &moved));
        assert!(!held_by(&[a.clone(), b], &moved));
        assert!(!held_by(&[], &moved));
    }
}

#[cfg(kani)]
mod proofs;
