use std::collections::HashMap;
use std::sync::OnceLock;

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};
use unicode_script::{Script, UnicodeScript};

const BASE: u64 = 36;
const T_MIN: u64 = 1;
const T_MAX: u64 = 26;
const SKEW: u64 = 38;
const DAMP: u64 = 700;
const INITIAL_BIAS: u64 = 72;
const INITIAL_N: u64 = 128;
const MAX_CODE_POINT: u64 = 0x10ffff;

fn adapt(delta: u64, points: u64, first: bool) -> u64 {
    let mut delta = if first { delta / DAMP } else { delta >> 1 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) >> 1 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + ((BASE - T_MIN + 1) * delta) / (delta + SKEW)
}

fn threshold(k: u64, bias: u64) -> u64 {
    if k <= bias {
        T_MIN
    } else if k >= bias + T_MAX {
        T_MAX
    } else {
        k - bias
    }
}

fn digit_value(c: u8) -> u64 {
    match c {
        b'0'..=b'9' => u64::from(c) - 22,
        b'A'..=b'Z' => u64::from(c - b'A'),
        b'a'..=b'z' => u64::from(c - b'a'),
        _ => BASE,
    }
}

fn digit_char(d: u64) -> char {
    if d < 26 {
        char::from(b'a' + d as u8)
    } else {
        char::from((d + 22) as u8)
    }
}

fn punycode_decode(input: &str) -> Option<String> {
    if !input.is_ascii() {
        return None;
    }
    let bytes = input.as_bytes();
    let delimiter = input.rfind('-').filter(|&d| d > 0);
    let mut output: Vec<u64> = bytes[..delimiter.unwrap_or(0)]
        .iter()
        .map(|&b| u64::from(b))
        .collect();
    let mut n = INITIAL_N;
    let mut bias = INITIAL_BIAS;
    let mut i: u64 = 0;
    let mut index = delimiter.map_or(0, |d| d + 1);
    while index < bytes.len() {
        let old_i = i;
        let mut w: u64 = 1;
        let mut k = BASE;
        loop {
            if index >= bytes.len() {
                return None;
            }
            let digit = digit_value(bytes[index]);
            index += 1;
            if digit >= BASE || digit > (MAX_CODE_POINT - i) / w {
                return None;
            }
            i += digit * w;
            let t = threshold(k, bias);
            if digit < t {
                break;
            }
            w *= BASE - t;
            k += BASE;
        }
        let points = output.len() as u64 + 1;
        bias = adapt(i - old_i, points, old_i == 0);
        n += i / points;
        i %= points;
        if n > MAX_CODE_POINT || (0xd800..=0xdfff).contains(&n) {
            return None;
        }
        output.insert(i as usize, n);
        i += 1;
    }
    output
        .into_iter()
        .map(|c| char::from_u32(c as u32))
        .collect()
}

pub fn punycode_encode(input: &str) -> String {
    let points: Vec<u64> = input.chars().map(|c| u64::from(c as u32)).collect();
    let mut output: String = input.chars().filter(char::is_ascii).collect();
    let basic = output.len() as u64;
    let mut handled = basic;
    if basic > 0 {
        output.push('-');
    }
    let mut n = INITIAL_N;
    let mut delta: u64 = 0;
    let mut bias = INITIAL_BIAS;
    while (handled as usize) < points.len() {
        let Some(m) = points.iter().copied().filter(|&c| c >= n).min() else {
            break;
        };
        delta += (m - n) * (handled + 1);
        n = m;
        for &c in &points {
            if c < n {
                delta += 1;
            }
            if c != n {
                continue;
            }
            let mut q = delta;
            let mut k = BASE;
            loop {
                let t = threshold(k, bias);
                if q < t {
                    break;
                }
                output.push(digit_char(t + (q - t) % (BASE - t)));
                q = (q - t) / (BASE - t);
                k += BASE;
            }
            output.push(digit_char(q));
            bias = adapt(delta, handled + 1, handled == basic);
            delta = 0;
            handled += 1;
        }
        delta += 1;
        n += 1;
    }
    output
}

fn nfc(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(text)
        .into_owned()
}

fn nfkc(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .into_owned()
}

fn nfd(text: &str) -> String {
    DecomposingNormalizerBorrowed::new_nfd()
        .normalize(text)
        .into_owned()
}

fn category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(category(c))
}

fn is_decimal(c: char) -> bool {
    category(c) == GeneralCategory::DecimalNumber
}

fn has_scx(c: char, script: Script) -> bool {
    let extension = c.script_extension();
    !extension.is_common() && !extension.is_inherited() && extension.contains_script(script)
}

const SCRIPTS: [Script; 29] = [
    Script::Latin,
    Script::Greek,
    Script::Cyrillic,
    Script::Armenian,
    Script::Hebrew,
    Script::Arabic,
    Script::Thaana,
    Script::Devanagari,
    Script::Bengali,
    Script::Gurmukhi,
    Script::Gujarati,
    Script::Oriya,
    Script::Tamil,
    Script::Telugu,
    Script::Kannada,
    Script::Malayalam,
    Script::Sinhala,
    Script::Thai,
    Script::Lao,
    Script::Tibetan,
    Script::Myanmar,
    Script::Georgian,
    Script::Hangul,
    Script::Ethiopic,
    Script::Khmer,
    Script::Hiragana,
    Script::Katakana,
    Script::Bopomofo,
    Script::Han,
];

const fn bit(script: usize) -> u64 {
    1 << script
}

const LATIN: u64 = bit(0);
const GREEK: u64 = bit(1);
const CYRILLIC: u64 = bit(2);
const HANGUL: u64 = bit(22);
const HIRAGANA: u64 = bit(25);
const KATAKANA: u64 = bit(26);
const BOPOMOFO: u64 = bit(27);
const HAN: u64 = bit(28);
const HANB: u64 = bit(29);
const JPAN: u64 = bit(30);
const KORE: u64 = bit(31);

fn scripts_of(c: char) -> Option<u64> {
    let scripts = SCRIPTS
        .iter()
        .enumerate()
        .filter(|&(_, &script)| has_scx(c, script))
        .fold(0, |set, (index, _)| set | bit(index));
    if scripts != 0 {
        return Some(scripts);
    }
    matches!(c.script(), Script::Common | Script::Inherited).then_some(0)
}

fn augmented(scripts: u64) -> u64 {
    let mut set = scripts;
    if set & HAN != 0 {
        set |= HANB | JPAN | KORE;
    }
    if set & (HIRAGANA | KATAKANA) != 0 {
        set |= JPAN;
    }
    if set & HANGUL != 0 {
        set |= KORE;
    }
    if set & BOPOMOFO != 0 {
        set |= HANB;
    }
    set
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restriction {
    Ascii,
    Single,
    Highly,
    Moderately,
    Minimal,
}

fn intersect(sets: impl Iterator<Item = u64>) -> Option<u64> {
    sets.fold(None, |acc, set| Some(acc.map_or(set, |a| a & set)))
}

fn restriction_level(chars: &[char]) -> Restriction {
    if chars.iter().all(char::is_ascii) {
        return Restriction::Ascii;
    }
    let sets: Vec<u64> = chars
        .iter()
        .map(|&c| augmented(scripts_of(c).unwrap_or(0)))
        .filter(|&set| set != 0)
        .collect();
    let all = intersect(sets.iter().copied());
    if all.is_none_or(|set| set != 0) {
        return Restriction::Single;
    }
    let non_latin = intersect(sets.iter().copied().filter(|set| set & LATIN == 0));
    let Some(non_latin) = non_latin.filter(|&set| set != 0) else {
        return Restriction::Minimal;
    };
    if non_latin & (HANB | JPAN | KORE) != 0 {
        return Restriction::Highly;
    }
    if non_latin & (CYRILLIC | GREEK) == 0 {
        return Restriction::Moderately;
    }
    Restriction::Minimal
}

fn digit_systems(chars: &[char]) -> usize {
    let mut zeros: Vec<u32> = Vec::new();
    for &c in chars {
        if !is_decimal(c) {
            continue;
        }
        let cp = c as u32;
        let mut zero = cp;
        while zero > 0 && char::from_u32(zero - 1).is_some_and(is_decimal) && cp - zero < 9 {
            zero -= 1;
        }
        if !zeros.contains(&zero) {
            zeros.push(zero);
        }
    }
    zeros.len()
}

fn is_allowed_common(c: char) -> bool {
    matches!(c as u32,
        0x2d | 0xb7 | 0x30fb | 0x30fc | 0x3005..=0x3007 | 0x300..=0x304 | 0x306..=0x30c | 0x30f
        | 0x311 | 0x313 | 0x314 | 0x31b | 0x323..=0x328 | 0x32d | 0x32e | 0x330 | 0x331 | 0x335
        | 0x338 | 0x339)
}

fn is_identifier(c: char) -> bool {
    c == '-'
        || matches!(
            category(c),
            GeneralCategory::LowercaseLetter
                | GeneralCategory::OtherLetter
                | GeneralCategory::ModifierLetter
                | GeneralCategory::NonspacingMark
                | GeneralCategory::SpacingMark
                | GeneralCategory::DecimalNumber
        )
}

fn is_excluded(c: char) -> bool {
    matches!(c as u32,
        0x138 | 0x149 | 0x17f | 0x1c4..=0x1cc | 0x1dd | 0x180..=0x19f | 0x1a2..=0x1ae
        | 0x1b1..=0x1cc | 0x1f1..=0x1f3 | 0x1f6 | 0x1f7
        | 0x21c | 0x21d | 0x220..=0x225 | 0x234..=0x24f
        | 0x250..=0x258 | 0x25a..=0x2ff
        | 0x305 | 0x30d | 0x30e | 0x310 | 0x312 | 0x315..=0x31a | 0x31c..=0x322 | 0x329..=0x32c
        | 0x32f | 0x332..=0x334 | 0x336 | 0x337 | 0x33a..=0x36f
        | 0x370..=0x38f | 0x3cf..=0x3ff | 0x1f00..=0x1fff
        | 0x482..=0x489
        | 0x1d00..=0x1dbf | 0x1dc0..=0x1dff | 0x2c60..=0x2c7f | 0xa720..=0xa7ff | 0xab30..=0xab6f
        | 0x10a0..=0x10cf | 0x1c90..=0x1cbf
        | 0x964 | 0x965 | 0x970 | 0xe2f | 0xe46 | 0xeaf | 0xec6 | 0xf01..=0xf1f | 0xf2a..=0xf3f
        | 0x104a..=0x104f | 0x17d4..=0x17d6 | 0x17d8..=0x17db
        | 0x3031..=0x3035 | 0x303b | 0x303c | 0x3099..=0x309c | 0x309f | 0x30a0 | 0x30ff
        | 0x3131..=0x318e)
}

fn is_allowed(c: char) -> bool {
    if is_allowed_common(c) {
        return true;
    }
    if !is_identifier(c) || is_excluded(c) {
        return false;
    }
    let text = c.to_string();
    if nfkc(&text) != text || text.to_lowercase() != text {
        return false;
    }
    scripts_of(c).is_some()
}

fn is_deviation(c: char) -> bool {
    matches!(c, '\u{df}' | '\u{3c2}' | '\u{200c}' | '\u{200d}')
}

const DIGIT_LOOKALIKES: &str = "θ२২੨૨೩೭Շзҙӡउওਤ੩૩౩ဒვპ੫丩ㄐճ৪੪୫૭୨౨";

fn is_digit_lookalike(c: char) -> bool {
    DIGIT_LOOKALIKES.contains(c)
}

fn is_kana_exception(c: char) -> bool {
    matches!(c as u32, 0x3078..=0x307a | 0x30d8..=0x30da | 0x30fb..=0x30fe)
}

fn is_combining_diacritic(c: char) -> bool {
    matches!(c as u32, 0x300..=0x339)
}

fn is_lgc_or_ascii(c: char) -> bool {
    matches!(c.script(), Script::Latin | Script::Greek | Script::Cyrillic)
        || c.is_ascii_digit()
        || matches!(c, '.' | '_' | '-')
        || is_combining_diacritic(c)
}

struct WholeScript {
    script: Script,
    lookalikes: &'static str,
    tlds: &'static [&'static str],
}

const WHOLE_SCRIPT_CONFUSABLES: [WholeScript; 10] = [
    WholeScript {
        script: Script::Armenian,
        lookalikes: "ագզէլհյնոսւօՙ",
        tlds: &["am"],
    },
    WholeScript {
        script: Script::Cyrillic,
        lookalikes: "асԁеһіјӏорԗԛѕԝхуъЬҽпгѵѡ",
        tlds: &["bg", "by", "kz", "pyc", "ru", "su", "ua", "uz"],
    },
    WholeScript {
        script: Script::Ethiopic,
        lookalikes: "ሀሁሃሠሡሰሱሲቀቁበቡነኑኒከኮዐዑዕዖፀፁፐ",
        tlds: &["er", "et"],
    },
    WholeScript {
        script: Script::Georgian,
        lookalikes: "იოყჽ",
        tlds: &["ge"],
    },
    WholeScript {
        script: Script::Greek,
        lookalikes: "αικνρυωϲοτχ",
        tlds: &["gr"],
    },
    WholeScript {
        script: Script::Hebrew,
        lookalikes: "דוחיןסם",
        tlds: &["il"],
    },
    WholeScript {
        script: Script::Khmer,
        lookalikes: "ឧ",
        tlds: &["kh"],
    },
    WholeScript {
        script: Script::Lao,
        lookalikes: "ບປຍຮຣຨຫອພຟຝ໐",
        tlds: &["la"],
    },
    WholeScript {
        script: Script::Sinhala,
        lookalikes: "ථ",
        tlds: &["lk"],
    },
    WholeScript {
        script: Script::Thai,
        lookalikes: "ทนบพรหเแ๐ดลปฟม",
        tlds: &["th"],
    },
];

fn is_kana_han(c: char) -> bool {
    has_scx(c, Script::Katakana) || has_scx(c, Script::Hiragana) || has_scx(c, Script::Han)
}

fn is_kana_lookalike(c: char) -> bool {
    matches!(
        c,
        '\u{30ce}'
            | '\u{30f3}'
            | '\u{30bd}'
            | '\u{30be}'
            | '\u{4e36}'
            | '\u{4e40}'
            | '\u{4e41}'
            | '\u{4e3f}'
    )
}

fn is_lower_ascii(c: char) -> bool {
    c.is_ascii_lowercase()
}

fn pair_matches(chars: &[char], test: impl Fn(char, char) -> bool) -> bool {
    chars.windows(2).any(|pair| test(pair[0], pair[1]))
}

fn sandwiched(chars: &[char], middle: impl Fn(char) -> bool, outer: impl Fn(char) -> bool) -> bool {
    (1..chars.len().saturating_sub(1)).any(|i| {
        middle(chars[i])
            && chars[..i].iter().all(|&c| outer(c))
            && chars[i + 1..].iter().all(|&c| outer(c))
    })
}

fn is_dangerous(chars: &[char]) -> bool {
    let katakana = |c: char| has_scx(c, Script::Katakana);
    let hiragana = |c: char| has_scx(c, Script::Hiragana);
    let han = |c: char| has_scx(c, Script::Han);
    let bopomofo = |c: char| has_scx(c, Script::Bopomofo);
    let lgc = |c: char| {
        has_scx(c, Script::Latin) || has_scx(c, Script::Greek) || has_scx(c, Script::Cyrillic)
    };
    let starts = |test: &dyn Fn(char) -> bool| chars.first().is_some_and(|&c| test(c));
    pair_matches(chars, |a, b| !is_kana_han(a) && is_kana_lookalike(b))
        || pair_matches(chars, |a, b| is_kana_lookalike(a) && !is_kana_han(b))
        || sandwiched(chars, |c| matches!(c as u32, 0x3078..=0x307a), katakana)
        || sandwiched(chars, |c| matches!(c as u32, 0x30d8..=0x30da), hiragana)
        || pair_matches(chars, |a, b| {
            !(katakana(a) || hiragana(a)) && b == '\u{30fc}'
        })
        || starts(&|c| c == '\u{30fc}')
        || pair_matches(chars, |a, b| {
            !katakana(a) && matches!(b, '\u{30fd}' | '\u{30fe}')
        })
        || starts(&|c| matches!(c, '\u{30fd}' | '\u{30fe}'))
        || pair_matches(chars, |a, b| {
            (is_lower_ascii(a) && b == '\u{30fb}') || (a == '\u{30fb}' && is_lower_ascii(b))
        })
        || pair_matches(chars, |a, b| {
            (!han(a) && b == '\u{4e00}') || (a == '\u{4e00}' && !han(b))
        })
        || pair_matches(chars, |a, b| {
            (!bopomofo(a) && b == '\u{3127}') || (a == '\u{3127}' && !bopomofo(b))
        })
        || pair_matches(chars, |a, b| !lgc(a) && is_combining_diacritic(b))
        || pair_matches(chars, |a, b| a == '\u{131}' && is_combining_diacritic(b))
        || pair_matches(chars, |a, b| {
            matches!(a, 'i' | 'j' | 'l' | '\u{131}') && b == '\u{307}'
        })
        || pair_matches(chars, |a, b| {
            (is_lower_ascii(a) && matches!(b, '\u{585}' | '\u{581}'))
                || (matches!(a, '\u{585}' | '\u{581}') && is_lower_ascii(b))
        })
        || pair_matches(chars, |a, b| {
            (has_scx(a, Script::Armenian) && matches!(b, 'o' | 'g'))
                || (matches!(a, 'o' | 'g') && has_scx(b, Script::Armenian))
        })
        || pair_matches(chars, |a, b| {
            !has_scx(a, Script::Arabic) && matches!(b as u32, 0x64b..=0x652 | 0x670)
        })
        || pair_matches(chars, |a, b| !has_scx(a, Script::Hebrew) && b == '\u{5b4}')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpoofReason {
    Invalid,
    DisallowedCharacter,
    Invisible,
    MixedNumbers,
    MixedScripts,
    DeviationCharacter,
    TldSpecificCharacter,
    UnsafeMiddleDot,
    DigitLookalikes,
    WholeScriptConfusable,
    NonAsciiLatinMixed,
    DangerousPattern,
    TopDomainLookalike,
}

fn label_spoof_reason(label: &str, tld: &str) -> Option<SpoofReason> {
    let chars: Vec<char> = label.chars().collect();
    if chars.is_empty() {
        return Some(SpoofReason::Invalid);
    }
    if !chars.iter().all(|&c| is_allowed(c)) {
        return Some(SpoofReason::DisallowedCharacter);
    }
    if chars
        .windows(2)
        .any(|pair| pair[0] == pair[1] && is_mark(pair[1]))
    {
        return Some(SpoofReason::Invisible);
    }
    if digit_systems(&chars) > 1 {
        return Some(SpoofReason::MixedNumbers);
    }
    let level = restriction_level(&chars);
    if level == Restriction::Minimal {
        return Some(SpoofReason::MixedScripts);
    }
    if chars.iter().any(|&c| is_deviation(c)) {
        return Some(SpoofReason::DeviationCharacter);
    }
    if chars.len() > 1 && tld != "is" && chars.iter().any(|&c| matches!(c, 'þ' | 'ð')) {
        return Some(SpoofReason::TldSpecificCharacter);
    }
    if chars.len() > 1 && tld != "az" && chars.contains(&'ə') {
        return Some(SpoofReason::TldSpecificCharacter);
    }
    if chars.contains(&'·') {
        let unsafe_dot = (0..chars.len()).any(|i| {
            chars[i] == '·'
                && (i == 0 || i + 1 == chars.len() || chars[i - 1] != 'l' || chars[i + 1] != 'l')
        });
        if tld != "cat" || unsafe_dot {
            return Some(SpoofReason::UnsafeMiddleDot);
        }
    }
    if level == Restriction::Ascii {
        return None;
    }
    if chars.iter().any(|&c| is_digit_lookalike(c))
        && chars
            .iter()
            .all(|&c| c.is_ascii_digit() || is_digit_lookalike(c))
    {
        return Some(SpoofReason::DigitLookalikes);
    }
    if level == Restriction::Single
        && !chars.iter().any(|&c| is_kana_exception(c))
        && !chars.iter().any(|&c| is_combining_diacritic(c))
    {
        let unicode_tld = decode_label(tld).unwrap_or_else(|| tld.to_owned());
        for confusable in &WHOLE_SCRIPT_CONFUSABLES {
            let mut letters = chars
                .iter()
                .filter(|c| c.script() == confusable.script)
                .peekable();
            if letters.peek().is_none() || !letters.all(|&c| confusable.lookalikes.contains(c)) {
                continue;
            }
            let tld_uses_script = !unicode_tld.is_empty()
                && unicode_tld.chars().all(|c| c.script() == confusable.script);
            if !confusable.tlds.contains(&tld) && !tld_uses_script {
                return Some(SpoofReason::WholeScriptConfusable);
            }
        }
        return None;
    }
    if chars
        .iter()
        .any(|&c| c.script() == Script::Latin && !is_lower_ascii(c))
        && !chars.iter().all(|&c| is_lgc_or_ascii(c))
    {
        return Some(SpoofReason::NonAsciiLatinMixed);
    }
    if is_dangerous(&chars) {
        return Some(SpoofReason::DangerousPattern);
    }
    None
}

const MAX_LABEL_BYTES: usize = 63;
const MAX_HOST_BYTES: usize = 253;

fn decode_label(label: &str) -> Option<String> {
    if label.len() > MAX_LABEL_BYTES {
        return None;
    }
    if !label
        .get(..4)
        .is_some_and(|head| head.eq_ignore_ascii_case("xn--"))
    {
        return None;
    }
    let ascii = label[4..].to_lowercase();
    let unicode = punycode_decode(&ascii)?;
    if unicode.is_ascii() {
        return None;
    }
    if nfc(&unicode) != unicode
        || unicode.to_lowercase() != unicode
        || punycode_encode(&unicode) != ascii
    {
        return None;
    }
    Some(unicode)
}

const TOP_DOMAINS: &str = concat!(
    "google.com youtube.com facebook.com instagram.com twitter.com x.com whatsapp.com wikipedia.org amazon.com ",
    "apple.com icloud.com microsoft.com live.com outlook.com office.com bing.com linkedin.com netflix.com yahoo.com ",
    "reddit.com tiktok.com github.com gitlab.com paypal.com ebay.com dropbox.com adobe.com spotify.com twitch.tv ",
    "discord.com slack.com zoom.us notion.so figma.com openai.com chatgpt.com anthropic.com claude.ai stripe.com ",
    "shopify.com coinbase.com binance.com kraken.com blockchain.com metamask.io chase.com bankofamerica.com ",
    "wellsfargo.com citi.com americanexpress.com capitalone.com hsbc.com barclays.co.uk santander.com revolut.com ",
    "wise.com venmo.com cash.app booking.com airbnb.com expedia.com uber.com lyft.com doordash.com walmart.com ",
    "target.com bestbuy.com costco.com etsy.com aliexpress.com alibaba.com temu.com shein.com baidu.com qq.com ",
    "weibo.com yandex.ru vk.com mail.ru ok.ru naver.com kakao.com line.me rakuten.co.jp yahoo.co.jp amazon.co.jp ",
    "amazon.co.uk amazon.de amazon.fr amazon.in bbc.co.uk bbc.com cnn.com nytimes.com theguardian.com ",
    "washingtonpost.com wsj.com bloomberg.com reuters.com forbes.com medium.com substack.com wordpress.com ",
    "blogger.com tumblr.com pinterest.com quora.com stackoverflow.com imdb.com steampowered.com steamcommunity.com ",
    "epicgames.com roblox.com playstation.com xbox.com nintendo.com ea.com battle.net salesforce.com atlassian.com ",
    "trello.com asana.com canva.com docusign.com okta.com cloudflare.com godaddy.com squarespace.com wix.com ",
    "mozilla.org duckduckgo.com proton.me protonmail.com gmail.com googledrive.com fedex.com ups.com usps.com dhl.com ",
    "fidelity.com schwab.com vanguard.com robinhood.com etrade.com morganstanley.com goldmansachs.com jpmorgan.com ",
    "usbank.com pnc.com truist.com tdbank.com citibank.com discover.com ally.com sofi.com chime.com usaa.com ",
    "navyfederal.org ameriprise.com edwardjones.com merrilledge.com interactivebrokers.com webull.com ",
    "intuit.com turbotax.com creditkarma.com experian.com equifax.com transunion.com zellepay.com klarna.com ",
    "affirm.com gemini.com crypto.com bitstamp.net okx.com bybit.com kucoin.com ledger.com trezor.io ",
    "irs.gov ssa.gov gov.uk"
);

fn confusable(c: char) -> Option<&'static str> {
    Some(match c {
        'ø' => "o",
        'đ' => "d",
        'ħ' => "h",
        'ı' => "i",
        'ł' => "l",
        'ŧ' => "t",
        'ð' => "d",
        'þ' => "p",
        'ə' => "e",
        'ß' => "ss",
        'œ' => "oe",
        'æ' => "ae",
        'а' => "a",
        'в' => "b",
        'е' => "e",
        'з' => "3",
        'и' => "u",
        'к' => "k",
        'м' => "m",
        'н' => "h",
        'о' => "o",
        'п' => "n",
        'р' => "p",
        'с' => "c",
        'т' => "t",
        'у' => "y",
        'х' => "x",
        'ь' => "b",
        'ѕ' => "s",
        'і' => "i",
        'ј' => "j",
        'ԁ' => "d",
        'һ' => "h",
        'ӏ' => "l",
        'ԛ' => "q",
        'ԝ' => "w",
        'ҽ' => "e",
        'ѵ' => "v",
        'ѡ' => "w",
        'г' => "r",
        'α' => "a",
        'ι' => "i",
        'κ' => "k",
        'ν' => "v",
        'ο' => "o",
        'ρ' => "p",
        'τ' => "t",
        'υ' => "u",
        'χ' => "x",
        'ω' => "w",
        'ϲ' => "c",
        'օ' => "o",
        'ս' => "u",
        'հ' => "h",
        'ց' => "g",
        'ք' => "p",
        'զ' => "q",
        'ո' => "n",
        '0' => "o",
        '1' => "l",
        'm' => "rn",
        'w' => "vv",
        _ => return None,
    })
}

fn skeleton(text: &str) -> String {
    let bare: String = nfd(text).chars().filter(|&c| !is_mark(c)).collect();
    let mut out = String::with_capacity(bare.len());
    for c in bare.to_lowercase().chars() {
        match confusable(c) {
            Some(mapped) => out.push_str(mapped),
            None => out.push(c),
        }
    }
    out
}

fn top_skeletons() -> &'static HashMap<String, &'static str> {
    static SKELETONS: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    SKELETONS.get_or_init(|| {
        TOP_DOMAINS
            .split(' ')
            .map(|domain| (skeleton(domain), domain))
            .collect()
    })
}

fn similar_top_domain(host: &str) -> Option<&'static str> {
    let bare = host.strip_prefix("www.").unwrap_or(host);
    let bare = bare.strip_suffix('.').unwrap_or(bare);
    let labels: Vec<&str> = bare.split('.').collect();
    let tail = |count: usize| labels[labels.len().saturating_sub(count)..].join(".");
    [bare.to_owned(), tail(2), tail(3)]
        .into_iter()
        .find_map(|candidate| {
            top_skeletons()
                .get(&skeleton(&candidate))
                .copied()
                .filter(|&found| found != candidate)
        })
}

fn has_punycode_label(host: &str) -> bool {
    host.split('.').any(|label| label.starts_with("xn--"))
}

fn tld_of<'a>(labels: &[&'a str]) -> &'a str {
    [labels.len().checked_sub(1), labels.len().checked_sub(2)]
        .into_iter()
        .flatten()
        .filter(|&at| at > 0)
        .map(|at| labels[at])
        .find(|label| !label.is_empty())
        .unwrap_or("")
}

pub fn display_host(host: &str) -> String {
    if host.len() > MAX_HOST_BYTES + 1 {
        return host.to_owned();
    }
    let lower = host.to_lowercase();
    if !lower.split('.').any(|label| {
        label
            .get(..4)
            .is_some_and(|h| h.eq_ignore_ascii_case("xn--"))
    }) {
        return host.to_owned();
    }
    let labels: Vec<&str> = lower.split('.').collect();
    let tld = tld_of(&labels);
    let mut changed = false;
    let shown: Vec<String> = labels
        .iter()
        .map(|&label| match decode_label(label) {
            Some(unicode) if label_spoof_reason(&unicode, tld).is_none() => {
                changed = true;
                unicode
            }
            _ => label.to_owned(),
        })
        .collect();
    if !changed {
        return host.to_owned();
    }
    let result = shown.join(".");
    if similar_top_domain(&result).is_some() {
        return host.to_owned();
    }
    result
}

pub fn host_spoof_reason(host: &str) -> Option<SpoofReason> {
    let lower = host.to_lowercase();
    let labels: Vec<&str> = lower.split('.').collect();
    let tld = tld_of(&labels);
    for label in &labels {
        if !label.starts_with("xn--") {
            continue;
        }
        let Some(unicode) = decode_label(label) else {
            return Some(SpoofReason::Invalid);
        };
        if let Some(reason) = label_spoof_reason(&unicode, tld) {
            return Some(reason);
        }
    }
    (display_host(host) == host && has_punycode_label(&lower))
        .then_some(SpoofReason::TopDomainLookalike)
}

fn is_host_deviation(c: char) -> bool {
    matches!(
        c,
        '\u{df}' | '\u{3c2}' | '\u{200c}' | '\u{200d}' | '\u{3002}' | '\u{ff0e}' | '\u{ff61}'
    )
}

fn is_unicode_label(label: &str) -> bool {
    let count = label.chars().count();
    (1..=63).contains(&count)
        && label.chars().all(|c| {
            c == '-'
                || [
                    GeneralCategoryGroup::Letter,
                    GeneralCategoryGroup::Mark,
                    GeneralCategoryGroup::Number,
                ]
                .iter()
                .any(|group| group.contains(category(c)))
        })
}

pub fn ascii_host(host: &str) -> Option<String> {
    if host.is_ascii() {
        return Some(host.to_owned());
    }
    let lower = nfc(host).to_lowercase();
    if lower.chars().any(is_host_deviation) || nfkc(&lower) != lower {
        return None;
    }
    let labels = lower
        .split('.')
        .map(|label| {
            if label.is_ascii() {
                return Some(label.to_owned());
            }
            if !is_unicode_label(label) || label.starts_with('-') || label.ends_with('-') {
                return None;
            }
            let encoded = format!("xn--{}", punycode_encode(label));
            (encoded.len() <= 63).then_some(encoded)
        })
        .collect::<Option<Vec<String>>>()?;
    let ascii = labels.join(".");
    host_spoof_reason(&ascii).is_none().then_some(ascii)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ascii(unicode: &str) -> String {
        nfc(unicode)
            .to_lowercase()
            .split('.')
            .map(|label| {
                if label.is_ascii() {
                    label.to_owned()
                } else {
                    format!("xn--{}", punycode_encode(label))
                }
            })
            .collect::<Vec<_>>()
            .join(".")
    }

    fn shown(unicode: &str) -> String {
        display_host(&ascii(unicode))
    }

    #[test]
    fn punycode_round_trips_the_rfc_samples() {
        assert_eq!(punycode_encode("bücher"), "bcher-kva");
        assert_eq!(punycode_encode("münchen"), "mnchen-3ya");
        assert_eq!(punycode_encode("例え"), "r8jz45g");
        assert_eq!(punycode_decode("bcher-kva").as_deref(), Some("bücher"));
        assert_eq!(punycode_decode("80ak6aa92e").as_deref(), Some("аррӏе"));
        assert_eq!(punycode_decode("-abc"), None);
        assert_eq!(punycode_decode("bü-x"), None);
        assert_eq!(punycode_decode("99999999999"), None);
        for word in ["яндекс", "ikαa", "カヘカ", "ai\u{307}b", "日本語"] {
            assert_eq!(
                punycode_decode(&punycode_encode(word)).as_deref(),
                Some(word)
            );
        }
    }

    #[test]
    fn mixing_latin_with_cyrillic_or_greek_stays_punycode() {
        assert_eq!(shown("аpple.com"), "xn--pple-43d.com");
        assert_eq!(
            host_spoof_reason(&ascii("аpple.com")),
            Some(SpoofReason::MixedScripts)
        );
        assert_eq!(
            host_spoof_reason(&ascii("gοogle.net")),
            Some(SpoofReason::MixedScripts)
        );
        assert_eq!(
            host_spoof_reason(&ascii("пα.com")),
            Some(SpoofReason::MixedScripts)
        );
    }

    #[test]
    fn whole_script_confusables_stay_punycode_outside_their_tlds() {
        assert_eq!(shown("аррӏе.com"), "xn--80ak6aa92e.com");
        assert_eq!(
            host_spoof_reason("xn--80ak6aa92e.com"),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(shown("аррӏе.ru"), "аррӏе.ru");
        assert_eq!(shown("аррӏе.рф"), "аррӏе.рф");
        assert_eq!(
            host_spoof_reason(&ascii("ικα.com")),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(shown("ικα.gr"), "ικα.gr");
        assert_eq!(
            host_spoof_reason(&ascii("ოყ.com")),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(
            host_spoof_reason(&ascii("ทน.com")),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(
            host_spoof_reason(&ascii("օս.com")),
            Some(SpoofReason::WholeScriptConfusable)
        );
    }

    #[test]
    fn hosts_and_labels_past_the_dns_limits_are_never_decoded() {
        let huge_label = format!("xn--{}-{}.com", "a".repeat(100_000), "b".repeat(100_000));
        assert_eq!(display_host(&huge_label), huge_label);
        assert_eq!(host_spoof_reason(&huge_label), Some(SpoofReason::Invalid));
        let long_label = format!("{}.de", ascii(&format!("{}ü", "m".repeat(60))));
        assert!(long_label.split('.').next().unwrap().len() > MAX_LABEL_BYTES);
        assert_eq!(display_host(&long_label), long_label);
        let many = format!("{}xn--mnchen-3ya.de", "a.".repeat(130));
        assert!(many.len() > MAX_HOST_BYTES + 1);
        assert_eq!(display_host(&many), many);
        assert_eq!(shown("münchen.de"), "münchen.de");
    }

    #[test]
    fn an_empty_tld_never_counts_as_a_tld_in_the_confusables_script() {
        assert_eq!(display_host("xn--80ak6aa92e.."), "xn--80ak6aa92e..");
        assert_eq!(
            host_spoof_reason("xn--80ak6aa92e.."),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(
            host_spoof_reason("xn--80ak6aa92e.com."),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(display_host("xn--80ak6aa92e.ru."), "аррӏе.ru.");
        assert_eq!(display_host("xn--80ak6aa92e."), "xn--80ak6aa92e.");
        assert_eq!(display_host("xn--80ak6aa92e"), "xn--80ak6aa92e");
        assert_eq!(
            host_spoof_reason("xn--80ak6aa92e."),
            Some(SpoofReason::WholeScriptConfusable)
        );
        assert_eq!(host_spoof_reason("xn--80ak6aa92e.ru."), None);
    }

    #[test]
    fn dangerous_patterns() {
        assert_eq!(
            host_spoof_reason(&ascii("aノb.com")),
            Some(SpoofReason::DangerousPattern)
        );
        assert_eq!(
            host_spoof_reason(&ascii("abcン.com")),
            Some(SpoofReason::DangerousPattern)
        );
        assert_eq!(host_spoof_reason(&ascii("カヘカ.jp")), None);
        assert_eq!(
            host_spoof_reason(&ascii("カへカ.jp")),
            Some(SpoofReason::DangerousPattern)
        );
        assert_eq!(
            host_spoof_reason(&ascii("ーabc.jp")),
            Some(SpoofReason::DangerousPattern)
        );
        assert_eq!(
            host_spoof_reason(&format!("xn--{}.com", punycode_encode("ai\u{307}b"))),
            Some(SpoofReason::DangerousPattern)
        );
        assert_eq!(
            host_spoof_reason(&ascii("oհ.com")),
            Some(SpoofReason::DangerousPattern)
        );
    }

    #[test]
    fn plain_unicode_hosts_show_and_lookalikes_of_top_domains_do_not() {
        assert_eq!(shown("bücher.de"), "bücher.de");
        assert_eq!(shown("münchen.de"), "münchen.de");
        assert_eq!(shown("例え.jp"), "例え.jp");
        assert_eq!(host_spoof_reason(&ascii("bücher.de")), None);
        assert_eq!(
            host_spoof_reason(&ascii("gøøgle.com")),
            Some(SpoofReason::TopDomainLookalike)
        );
        assert_eq!(host_spoof_reason("xn--zz.com"), Some(SpoofReason::Invalid));
        assert_eq!(host_spoof_reason("example.com"), None);
        assert_eq!(display_host("example.com"), "example.com");
    }

    #[test]
    fn ascii_host_encodes_clean_idns_and_rejects_ambiguous_ones() {
        assert_eq!(ascii_host("bücher.de").as_deref(), Some("xn--bcher-kva.de"));
        assert_eq!(ascii_host("BÜCHER.de").as_deref(), Some("xn--bcher-kva.de"));
        assert_eq!(
            ascii_host("shop.bücher.de").as_deref(),
            Some("shop.xn--bcher-kva.de")
        );
        assert_eq!(ascii_host("Bank.Example").as_deref(), Some("Bank.Example"));
        assert_eq!(
            ascii_host("яндекс.рф").as_deref(),
            Some("xn--d1acpjx3f.xn--p1ai")
        );
        assert_eq!(
            ascii_host("bu\u{308}cher.de").as_deref(),
            Some("xn--bcher-kva.de")
        );
        for host in [
            "straße.de",
            "bücher。de",
            "ｂücher.de",
            "bü cher.de",
            "аррӏе.com",
            "-bücher.de",
            "bücher-.de",
            "bü\u{200d}cher.de",
            "bücher!.de",
            "gøøgle.com",
        ] {
            assert_eq!(ascii_host(host), None, "{host}");
        }
        assert_eq!(ascii_host(&format!("{}.de", "ü".repeat(63))), None);
    }
}
