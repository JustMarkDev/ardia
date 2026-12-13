use std::cmp::Ordering;

const FOLDS: &[(char, char)] = &[
    ('à', 'a'),
    ('á', 'a'),
    ('â', 'a'),
    ('ã', 'a'),
    ('ä', 'a'),
    ('å', 'a'),
    ('ā', 'a'),
    ('ă', 'a'),
    ('ą', 'a'),
    ('ç', 'c'),
    ('ć', 'c'),
    ('ĉ', 'c'),
    ('ċ', 'c'),
    ('č', 'c'),
    ('ď', 'd'),
    ('đ', 'd'),
    ('è', 'e'),
    ('é', 'e'),
    ('ê', 'e'),
    ('ë', 'e'),
    ('ē', 'e'),
    ('ĕ', 'e'),
    ('ė', 'e'),
    ('ę', 'e'),
    ('ě', 'e'),
    ('ĝ', 'g'),
    ('ğ', 'g'),
    ('ġ', 'g'),
    ('ģ', 'g'),
    ('ĥ', 'h'),
    ('ħ', 'h'),
    ('ì', 'i'),
    ('í', 'i'),
    ('î', 'i'),
    ('ï', 'i'),
    ('ĩ', 'i'),
    ('ī', 'i'),
    ('ĭ', 'i'),
    ('į', 'i'),
    ('ı', 'i'),
    ('ĵ', 'j'),
    ('ķ', 'k'),
    ('ĺ', 'l'),
    ('ļ', 'l'),
    ('ľ', 'l'),
    ('ŀ', 'l'),
    ('ł', 'l'),
    ('ñ', 'n'),
    ('ń', 'n'),
    ('ņ', 'n'),
    ('ň', 'n'),
    ('ò', 'o'),
    ('ó', 'o'),
    ('ô', 'o'),
    ('õ', 'o'),
    ('ö', 'o'),
    ('ø', 'o'),
    ('ō', 'o'),
    ('ŏ', 'o'),
    ('ő', 'o'),
    ('ŕ', 'r'),
    ('ŗ', 'r'),
    ('ř', 'r'),
    ('ś', 's'),
    ('ŝ', 's'),
    ('ş', 's'),
    ('š', 's'),
    ('ţ', 't'),
    ('ť', 't'),
    ('ŧ', 't'),
    ('ù', 'u'),
    ('ú', 'u'),
    ('û', 'u'),
    ('ü', 'u'),
    ('ũ', 'u'),
    ('ū', 'u'),
    ('ŭ', 'u'),
    ('ů', 'u'),
    ('ű', 'u'),
    ('ų', 'u'),
    ('ŵ', 'w'),
    ('ý', 'y'),
    ('ÿ', 'y'),
    ('ŷ', 'y'),
    ('ź', 'z'),
    ('ż', 'z'),
    ('ž', 'z'),
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Weight {
    class: u8,
    primary: u32,
}

struct Unit {
    weight: Weight,
    accent: u32,
    upper: bool,
}

fn unit(c: char) -> Unit {
    let lower = c.to_lowercase().next().unwrap_or(c);
    let upper = lower != c;
    let (base, accent) = FOLDS
        .iter()
        .find(|(from, _)| *from == lower)
        .map_or((lower, 0), |(_, to)| (*to, u32::from(lower)));
    let class = if c.is_whitespace() {
        0
    } else if c.is_ascii_digit() {
        2
    } else if base.is_ascii_lowercase() {
        3
    } else if c.is_alphanumeric() {
        4
    } else {
        1
    };
    Unit {
        weight: Weight {
            class,
            primary: u32::from(base),
        },
        accent,
        upper,
    }
}

pub fn locale_compare(a: &str, b: &str) -> Ordering {
    let left: Vec<Unit> = a.chars().map(unit).collect();
    let right: Vec<Unit> = b.chars().map(unit).collect();
    let primary = left
        .iter()
        .map(|u| u.weight)
        .cmp(right.iter().map(|u| u.weight));
    let secondary = || {
        left.iter()
            .map(|u| u.accent)
            .cmp(right.iter().map(|u| u.accent))
    };
    let tertiary = || {
        left.iter()
            .map(|u| u.upper)
            .cmp(right.iter().map(|u| u.upper))
    };
    primary
        .then_with(secondary)
        .then_with(tertiary)
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_compare_without_case_or_accents_first() {
        let mut names = vec![
            "work", "Zebra", "école", "Apple", "apple", "Écrire", "1st", " space", "_under",
        ];
        names.sort_by(|a, b| locale_compare(a, b));
        assert_eq!(
            names,
            vec![
                " space", "_under", "1st", "apple", "Apple", "école", "Écrire", "work", "Zebra"
            ]
        );
    }
}
