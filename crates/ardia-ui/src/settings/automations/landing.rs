use ardia_state::BrowserState;
use ardia_state::air_traffic::{LinkSource, OpenAs, RoutedBy, matches_url, parse_match_pattern};
use ardia_state::automation_rules::LinkHookAnswer;
use ardia_state::engines::is_web_page_url;
use ardia_state::link_routing::{
    LinkPreview, open_from_key, open_label, preview_link, preview_url, routable_profiles,
};
use ardia_state::windows::WindowKind;

use super::{LinkHookRow, LinkHookState};

fn is_http(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn decides(hook: &LinkHookRow, url: &str, source: &LinkSource) -> bool {
    let running = matches!(hook.state, LinkHookState::Active | LinkHookState::Approved);
    let names = [source.bundle_id.as_deref(), source.app_name.as_deref()];
    let from = hook.from.is_empty()
        || hook.from.iter().any(|wanted| {
            names
                .into_iter()
                .flatten()
                .any(|name| !name.is_empty() && name.to_lowercase() == wanted.to_lowercase())
        });
    let link = hook.patterns.is_empty()
        || is_http(url)
            && hook
                .patterns
                .iter()
                .any(|p| parse_match_pattern(p).is_ok_and(|spec| matches_url(&spec, url)));
    running && from && link
}

fn incognito_in_front(state: &BrowserState) -> bool {
    state
        .focus_order
        .iter()
        .filter_map(|id| state.windows.get(id))
        .find(|w| w.kind.shows_sidebar())
        .is_some_and(|w| w.kind == WindowKind::Incognito && w.profile_id.is_incognito())
}

fn without_hooks(
    state: &BrowserState,
    typed: &str,
    url: &str,
    source: &LinkSource,
) -> Option<LinkPreview> {
    if is_http(url) && incognito_in_front(state) {
        return Some(LinkPreview {
            title: crate::i18n::t("No rule catches it").to_owned(),
            detail: crate::i18n::t("Opens as a tab in the Incognito window in front.").to_owned(),
        });
    }
    preview_link(state, typed, source)
}

fn routed(
    state: &BrowserState,
    url: &str,
    profile: Option<&str>,
    open: Option<OpenAs>,
) -> Option<String> {
    let profiles = routable_profiles(state);
    let name = match profile {
        Some(given) => profiles
            .iter()
            .find(|(id, _)| id.as_str() == given)
            .or_else(|| {
                profiles
                    .iter()
                    .find(|(_, name)| name.to_lowercase() == given.to_lowercase())
            })
            .map(|(_, name)| name.clone())?,
        None => state
            .profile(state.last_active_profile().as_str())
            .map(|p| p.name.clone())
            .unwrap_or_default(),
    };
    let open = match open {
        Some(OpenAs::LittleArdia) if !is_web_page_url(url) => OpenAs::Tab,
        Some(open) => open,
        None if state.settings.open_links_in_little_ardia && is_web_page_url(url) => {
            OpenAs::LittleArdia
        }
        None => OpenAs::Tab,
    };
    let slots = [
        ("profile", name.as_str()),
        ("open", crate::i18n::t(open_label(open))),
    ];
    Some(if profile.is_some() {
        crate::i18n::tf("Opens in {profile} \u{b7} {open}", &slots)
    } else {
        crate::i18n::tf("Opens in {profile} (used last) \u{b7} {open}", &slots)
    })
}

pub fn preview(
    state: &BrowserState,
    hooks: &[LinkHookRow],
    typed: &str,
    source: &LinkSource,
) -> Option<LinkPreview> {
    let url = preview_url(typed).filter(|url| is_http(url))?;
    if matches!(state.route_link(&url, source).by, Some(RoutedBy::Rule(_))) {
        return preview_link(state, typed, source);
    }
    let otherwise = without_hooks(state, typed, &url, source)?;
    let Some(hook) = hooks.iter().find(|hook| decides(hook, &url, source)) else {
        return Some(otherwise);
    };
    let detail = match &hook.answer {
        LinkHookAnswer::Drop => {
            crate::i18n::t("This rule drops the link, so nothing opens.").to_owned()
        }
        LinkHookAnswer::Ask(program) => crate::i18n::tf(
            "{program} decides, and this test doesn't run it. If it gives no answer: {otherwise}",
            &[("program", program), ("otherwise", &otherwise.detail)],
        ),
        LinkHookAnswer::Route(route) => match routed(
            state,
            &url,
            route.profile.as_deref(),
            route.open.as_deref().and_then(open_from_key),
        ) {
            Some(detail) => detail,
            None => return Some(otherwise),
        },
    };
    Some(LinkPreview {
        title: crate::i18n::tf("Rule from hooks.json: {name}", &[("name", &hook.name)]),
        detail,
    })
}
