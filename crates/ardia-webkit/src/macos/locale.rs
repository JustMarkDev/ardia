use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::NSString;

fn locale(identifier: Option<&str>) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"NSLocale")?;
    unsafe {
        match identifier {
            Some(id) => msg_send![class, localeWithLocaleIdentifier: &*NSString::from_str(id)],
            None => msg_send![class, currentLocale],
        }
    }
}

fn name_in(locale: &AnyObject, code: &str) -> Option<String> {
    unsafe {
        let name: Option<Retained<NSString>> =
            msg_send![locale, localizedStringForCountryCode: &*NSString::from_str(code)];
        name.map(|n| n.to_string())
    }
}

pub fn country_name(code: &str) -> String {
    if code.is_empty() {
        return String::new();
    }
    locale(None)
        .and_then(|l| name_in(&l, code))
        .unwrap_or_else(|| code.to_owned())
}

pub fn current_region() -> Option<String> {
    let current = locale(None)?;
    unsafe {
        let code: Option<Retained<NSString>> = msg_send![&*current, countryCode];
        code.map(|c| c.to_string())
    }
}

pub fn region_code(value: &str, shown: &str) -> Option<String> {
    let candidates: Vec<String> = [value, shown]
        .iter()
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty())
        .collect();
    for candidate in &candidates {
        if candidate.chars().count() == 2 && candidate.chars().all(char::is_alphabetic) {
            return Some(candidate.to_uppercase());
        }
    }
    let class = AnyClass::get(c"NSLocale")?;
    let codes: Retained<AnyObject> = unsafe { msg_send![class, ISOCountryCodes] };
    let count: usize = unsafe { msg_send![&*codes, count] };
    let locales: Vec<Retained<AnyObject>> = [locale(None), locale(Some("en_US"))]
        .into_iter()
        .flatten()
        .collect();
    for candidate in &candidates {
        let wanted = candidate.to_lowercase();
        for index in 0..count {
            let code: Retained<NSString> = unsafe { msg_send![&*codes, objectAtIndex: index] };
            let code = code.to_string();
            if code.len() != 2 {
                continue;
            }
            if locales
                .iter()
                .any(|l| name_in(l, &code).is_some_and(|n| n.to_lowercase() == wanted))
            {
                return Some(code);
            }
        }
    }
    None
}
