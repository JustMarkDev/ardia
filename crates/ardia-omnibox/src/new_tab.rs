pub const NEW_TAB_ADDRESS: &str = "ardia://newtab";

const NEW_TAB_SCHEMES: [&str; 3] = ["ardia://", "chrome://", "chrome-native://"];
const NEW_TAB_HOST: &str = "newtab";

pub fn is_new_tab_address(url: &str) -> bool {
    let url = url.trim();
    NEW_TAB_SCHEMES.iter().any(|scheme| {
        let Some(rest) = url
            .get(..scheme.len())
            .filter(|given| given.eq_ignore_ascii_case(scheme))
            .and_then(|_| url.get(scheme.len()..))
        else {
            return false;
        };
        rest.get(..NEW_TAB_HOST.len())
            .is_some_and(|host| host.eq_ignore_ascii_case(NEW_TAB_HOST))
            && matches!(
                rest.get(NEW_TAB_HOST.len()..)
                    .and_then(|tail| tail.chars().next()),
                None | Some('/' | '?' | '#')
            )
    })
}

pub fn app_new_tab_address(url: String) -> String {
    if is_new_tab_address(&url) {
        NEW_TAB_ADDRESS.to_owned()
    } else {
        url
    }
}
