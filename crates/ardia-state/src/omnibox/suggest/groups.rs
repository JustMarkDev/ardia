use crate::groups::TabGroup;

use super::is_subsequence;

pub fn matching_groups<'a>(
    query: &str,
    groups: impl Iterator<Item = &'a TabGroup>,
) -> Vec<&'a TabGroup> {
    let q = query.trim().to_lowercase();
    let len = q.chars().count();
    if len == 0 {
        return Vec::new();
    }
    let mut hits: Vec<_> = groups
        .filter_map(|group| {
            let name = group.name.trim().to_lowercase();
            let rank = if name == q {
                0
            } else if len >= 2 && name.starts_with(&q) {
                1
            } else if len >= 2 && name.contains(&q) {
                2
            } else if len >= 3 && is_subsequence(&q, &name) {
                3
            } else {
                return None;
            };
            Some((rank, group))
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter()
        .take(if len >= 4 { 2 } else { 1 })
        .map(|(_, group)| group)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omnibox_groups_rank_names() {
        let groups = ["First Projects", "Projects archive", "Projects"].map(|name| {
            let mut group = TabGroup::new(
                crate::GroupId::new(name),
                Default::default(),
                Default::default(),
                vec![],
                0,
            );
            group.name = name.into();
            group
        });
        let names = |query| {
            matching_groups(query, groups.iter())
                .into_iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(" ProJects "), ["Projects", "Projects archive"]);
        assert_eq!(names("st pr"), ["First Projects"]);
        assert_eq!(names("prj"), ["First Projects"]);
        assert!(names("p").is_empty());
        assert!(names("unrelated").is_empty());
    }
}
