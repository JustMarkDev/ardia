use super::is_subsequence;

pub fn matching_groups<'a, G>(
    query: &str,
    groups: impl Iterator<Item = &'a G>,
    name_of: impl Fn(&'a G) -> &'a str,
) -> Vec<&'a G> {
    let q = query.trim().to_lowercase();
    let len = q.chars().count();
    if len == 0 {
        return Vec::new();
    }
    let mut hits: Vec<_> = groups
        .filter_map(|group| {
            let name = name_of(group).trim().to_lowercase();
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
        let groups = ["First Projects", "Projects archive", "Projects"];
        let names = |query| matching_groups(query, groups.iter(), |name| name);
        assert_eq!(names(" ProJects "), [&"Projects", &"Projects archive"]);
        assert_eq!(names("st pr"), [&"First Projects"]);
        assert_eq!(names("prj"), [&"First Projects"]);
        assert!(names("p").is_empty());
        assert!(names("unrelated").is_empty());
    }
}
