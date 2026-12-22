use ardia_omnibox::TabId as Tab;
use ardia_omnibox::copied_link as cl;
use ardia_omnibox::engines::{self, CustomSearchEngine, SearchEngine};
use ardia_omnibox::providers::{
    self as pr, ExtensionCandidate, ExtensionOpen, ProviderRow, ProviderSection,
};
use ardia_omnibox::site_search::{self as ss, *};
use ardia_omnibox::suggest::{self as sg, *};
use ardia_omnibox::{host_idn, url as u};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}
fn st(v: &Value) -> String {
    s(v).unwrap_or_default()
}
fn arr(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}
fn engine(v: &Value) -> SearchEngine {
    if let Some(id) = v.as_str().and_then(|v| v.strip_prefix("built-in:")) {
        return engines::engine_by_id(&engines::built_in_engines(), id);
    }
    SearchEngine {
        id: st(&v["id"]),
        name: st(&v["name"]),
        keyword: st(&v["keyword"]),
        url: st(&v["url"]),
        suggest_url: s(&v["suggestUrl"]),
        custom: v["custom"] == json!(true),
        extension: v["extension"]
            .as_object()
            .map(|e| (st(&e["id"]), st(&e["name"]))),
        brand_color: s(&v["brandColor"]),
    }
}
fn engine_list(v: &Value) -> Vec<SearchEngine> {
    arr(v)
        .iter()
        .flat_map(|e| {
            if e == "built-in" {
                engines::built_in_engines()
            } else {
                vec![engine(e)]
            }
        })
        .collect()
}
fn site(v: &Value) -> CustomSiteSearch {
    CustomSiteSearch {
        id: st(&v["id"]),
        name: st(&v["name"]),
        keyword: st(&v["keyword"]),
        url: st(&v["url"]),
        brand_color: s(&v["brandColor"]),
    }
}
fn site_out(x: &CustomSiteSearch) -> Value {
    clean(
        json!({"id": x.id, "name": x.name, "keyword": x.keyword, "url": x.url, "brandColor": x.brand_color}),
    )
}
fn scope(v: &Value) -> Option<SearchScope> {
    v.as_object()?;
    Some(SearchScope {
        kind: match v["kind"].as_str()? {
            "engine" => ScopeKind::Engine,
            "site" => ScopeKind::Site,
            "history" => ScopeKind::History,
            _ => ScopeKind::Provider,
        },
        name: st(&v["name"]),
        host: st(&v["host"]),
        url: st(&v["url"]),
        engine_id: s(&v["engineId"]),
        provider_id: s(&v["providerId"]),
        custom_site_id: None,
        brand_color: s(&v["brandColor"]),
    })
}
fn scope_out(x: Option<SearchScope>) -> Value {
    x.map_or(Value::Null, |x| clean(json!({"kind": match x.kind { ScopeKind::Engine => "engine", ScopeKind::Site => "site", ScopeKind::History => "history", ScopeKind::Provider => "provider" }, "name": x.name, "host": x.host, "url": x.url, "engineId": x.engine_id, "providerId": x.provider_id, "brandColor": x.brand_color})))
}
fn clean(v: Value) -> Value {
    match v {
        Value::Object(m) => m
            .into_iter()
            .filter(|(_, v)| !v.is_null() && *v != json!(false))
            .map(|(k, v)| (k, clean(v)))
            .collect(),
        Value::Array(a) => a.into_iter().map(clean).collect(),
        v => v,
    }
}
fn prow(v: &Value) -> ProviderRow {
    ProviderRow {
        title: st(&v["title"]),
        url: st(&v["url"]),
        subtitle: s(&v["subtitle"]),
        icon: s(&v["icon"]),
    }
}
fn prow_out(x: &ProviderRow) -> Value {
    json!({"title": x.title, "url": x.url, "subtitle": x.subtitle, "icon": x.icon})
}
fn section(v: &Value) -> ProviderSection {
    ProviderSection {
        id: st(&v["id"]),
        title: st(&v["title"]),
        rows: arr(&v["rows"]).iter().map(prow).collect(),
    }
}
fn ext(v: &Value) -> ExtensionCandidate {
    ExtensionCandidate {
        id: st(&v["id"]),
        title: st(&v["title"]),
        icon: s(&v["icon"]),
        action: v["action"] == json!(true),
        options: v["options"] == json!(true),
    }
}
fn sug_out(x: &Suggestion) -> Value {
    match x {
        Suggestion::Page {
            url,
            title,
            favicon,
            tab_id,
            bookmarked,
            visited,
        } => {
            json!({"kind":"page","url":url,"title":title,"favicon":favicon,"tabId":tab_id.as_ref().map(|t| t.as_str().to_owned()),"bookmarked":bookmarked,"visited":visited})
        }
        Suggestion::Search {
            query,
            url,
            engine,
            suggested,
            bang,
        } => {
            json!({"kind":"search","query":query,"url":url,"engine":engine,"suggested":suggested,"bang":bang})
        }
        Suggestion::Calc {
            expression,
            value,
            url,
        } => json!({"kind":"calc","expression":expression,"value":value,"url":url}),
        Suggestion::Action {
            id,
            title,
            hint,
            icon,
        } => json!({"kind":"action","id":id,"title":title,"hint":hint,"icon":icon}),
        Suggestion::Extension {
            id,
            title,
            icon,
            open,
        } => {
            json!({"kind":"extension","id":id,"title":title,"icon":icon,"open": if *open == ExtensionOpen::Action {"action"} else {"options"}})
        }
        Suggestion::Provider {
            provider_id,
            provider,
            title,
            url,
            subtitle,
            icon,
        } => {
            json!({"kind":"provider","providerId":provider_id,"provider":provider,"title":title,"url":url,"subtitle":subtitle,"icon":icon})
        }
    }
}
fn sug_in(v: &Value) -> Option<Suggestion> {
    Some(match v["kind"].as_str()? {
        "page" => Suggestion::Page {
            url: st(&v["url"]),
            title: st(&v["title"]),
            favicon: s(&v["favicon"]),
            tab_id: s(&v["tabId"]).map(|t| Tab::from(t.as_str())),
            bookmarked: v["bookmarked"] == json!(true),
            visited: v["visited"] == json!(true),
        },
        "search" => Suggestion::Search {
            query: st(&v["query"]),
            url: st(&v["url"]),
            engine: st(&v["engine"]),
            suggested: false,
            bang: false,
        },
        "calc" => Suggestion::Calc {
            expression: st(&v["expression"]),
            value: st(&v["value"]),
            url: st(&v["url"]),
        },
        "action" => Suggestion::Action {
            id: st(&v["id"]),
            title: st(&v["title"]),
            hint: None,
            icon: None,
        },
        "extension" => Suggestion::Extension {
            id: st(&v["id"]),
            title: st(&v["title"]),
            icon: None,
            open: if v["open"] == "options" {
                ExtensionOpen::Options
            } else {
                ExtensionOpen::Action
            },
        },
        "provider" => Suggestion::Provider {
            provider_id: st(&v["providerId"]),
            provider: st(&v["provider"]),
            title: st(&v["title"]),
            url: st(&v["url"]),
            subtitle: None,
            icon: None,
        },
        _ => return None,
    })
}
struct Src {
    engines: Vec<SearchEngine>,
    sites: Vec<CustomSiteSearch>,
    hosts: Vec<String>,
    providers: Vec<KeywordProvider>,
}
impl Src {
    fn of(v: &Value) -> Self {
        Src {
            engines: engine_list(&v["engines"]),
            sites: arr(&v["customSites"]).iter().map(site).collect(),
            hosts: arr(&v["hosts"]).iter().map(st).collect(),
            providers: arr(&v["providers"])
                .iter()
                .map(|p| KeywordProvider {
                    id: st(&p["id"]),
                    title: st(&p["title"]),
                    keyword: st(&p["keyword"]),
                    host: st(&p["host"]),
                    url: st(&p["url"]),
                })
                .collect(),
        }
    }
    fn get(&self) -> ScopeSources<'_> {
        ScopeSources {
            engines: &self.engines,
            custom_sites: &self.sites,
            hosts: &self.hosts,
            providers: &self.providers,
            hosts_sorted: false,
        }
    }
}
fn build(a: &[Value]) -> Option<Value> {
    let o = a.get(2).cloned().unwrap_or(json!({}));
    let google = engines::built_in_engines()[0].clone();
    let eng = if !o["engine"].is_null() {
        let e = engine(&o["engine"]);
        SearchEngine {
            id: "x".into(),
            ..e
        }
    } else {
        google
    };
    let pages = |k: &str| arr(&a[1][k]);
    let (h, b, t) = (pages("history"), pages("bookmarks"), pages("tabs"));
    fn row(v: &Value) -> Option<PageRow<'_>> {
        Some(PageRow {
            url: v["url"].as_str()?,
            title: v["title"].as_str()?,
            favicon: v["favicon"].as_str(),
            visits: v["visits"].as_u64().unwrap_or(0) as u32,
            last_visit: v["lastVisit"].as_f64().unwrap_or(0.) as i64,
        })
    }
    let index = SuggestionIndex::build(
        h.iter().map(row).collect::<Option<Vec<_>>>()?,
        b.iter().map(row).collect::<Option<Vec<_>>>()?,
    );
    let ids: Vec<Tab> = t.iter().map(|t| Tab::from(st(&t["id"]).as_str())).collect();
    let tabs: Vec<OpenTabRow<'_>> = t
        .iter()
        .zip(&ids)
        .map(|(t, id)| OpenTabRow {
            id,
            url: t["url"].as_str().unwrap_or(""),
            title: t["title"].as_str().unwrap_or(""),
            custom_title: t["customTitle"].as_str(),
            favicon: t["favicon"].as_str(),
        })
        .collect();
    let remote: Vec<String> = arr(&o["remote"]).iter().map(st).collect();
    let sites: Vec<(String, String)> = arr(&o["remoteSites"])
        .iter()
        .map(|x| (st(&x["url"]), st(&x["title"])))
        .collect();
    let actions: Vec<CommandAction> = arr(&o["actions"])
        .iter()
        .map(|x| CommandAction {
            id: st(&x["id"]),
            title: st(&x["title"]),
            keywords: arr(&x["keywords"]).iter().map(st).collect(),
            hint: s(&x["hint"]),
            icon: s(&x["icon"]),
        })
        .collect();
    let current = s(&o["currentTabId"]).map(|t| Tab::from(t.as_str()));
    let cu = s(&o["currentUrl"]);
    let sc = scope(&o["scope"]);
    let exts: Vec<_> = arr(&o["extensions"]).iter().map(ext).collect();
    let provs: Vec<_> = arr(&o["providers"]).iter().map(section).collect();
    let opt = SuggestOptions {
        limit: o["limit"].as_u64().unwrap_or(8) as usize,
        website_first: o["preference"] != "search",
        remote: &remote,
        remote_sites: &sites,
        actions: &actions,
        current_tab: current.as_ref(),
        current_url: cu.as_deref(),
        prevent_inline: o["preventInline"] == json!(true),
        switch_to_open_tab: o["switchToOpenTab"] == json!(true),
        scope: sc.as_ref(),
        extensions: &exts,
        providers: &provs,
        ..SuggestOptions::new(&eng, o["now"].as_f64().unwrap_or(1.79e12) as i64)
    };
    let r = build_suggestions(a[0].as_str()?, &index, &tabs, &opt);
    let mut via = Map::new();
    for (k, v) in &r.via {
        via.insert(k.clone(), json!(v.as_str()));
    }
    Some(
        json!({"items": r.items.iter().map(sug_out).collect::<Vec<_>>(), "completion": r.completion, "via": via}),
    )
}
fn run(f: &str, a: &[Value]) -> Option<Value> {
    let a0 = || a.first().map(st).unwrap_or_default();
    let a1 = || a.get(1).map(st).unwrap_or_default();
    Some(match f {
        "fixupUrl" => json!(u::fixup_url(a[0].as_str()?)),
        "resolveInput" => json!(u::resolve_input(a[0].as_str()?, &a1())),
        "spacedAddressGuess" => json!(u::spaced_address_guess(&a0())),
        "classifyPaste" => match u::classify_paste(a[0].as_str()?) { None => Value::Null, Some(u::PasteAction::Go(x)) => json!({"kind":"go","url":x}), Some(u::PasteAction::Search(x)) => json!({"kind":"search","query":x}) },
        "isJavaScriptUrl" => json!(u::is_javascript_url(a[0].as_str()?)),
        "sameAddress" => json!(u::same_address(&a0(), &a1())),
        "urlForDisplay" => json!(u::url_for_display(&a0())),
        "hostOf" => json!(u::host_of(&a0())),
        "breadcrumb" => json!({"host": u::breadcrumb_host(&a0())}),
        "displayUrl" => json!(u::display_url(&a0())),
        "displayHost" => json!(host_idn::display_host(&a0())),
        "hostSpoofReason" => host_idn::host_spoof_reason(&a0()).map_or(Value::Null, |r| { let d = format!("{r:?}"); json!(d[..1].to_lowercase() + &d[1..]) }),
        "punycodeEncode" => json!(host_idn::punycode_encode(&a0())),
        "cleanUrl" => json!(u::clean_url(&a0())),
        "cleanLinkTitle" => json!(cl::clean_link_title(&a0(), &a1()).unwrap_or_default()),
        "markdownLink" => json!(cl::markdown_link(&a0(), &a1())),
        "linkLines" => { let l: Vec<_> = arr(&a[0]).iter().map(|x| (st(&x[0]), st(&x[1]))).collect(); json!(cl::copied_links(l.iter().map(|(t, u)| (t.as_str(), u.as_str())), a[1] == json!(true))) }
        "validSearchTemplate" => json!(engines::valid_search_template(a[0].as_str()?)),
        "searchTemplateError" => json!(engines::search_template_error(a[0].as_str()?)),
        "engineHost" => json!(engine(&a[0]).host()),
        "searchUrl" => json!(engine(&a[0]).search_url(&a1())),
        "suggestRequestUrl" => json!(engine(&a[0]).suggest_request(&a1()).map(ardia_omnibox::SuggestRequest::into_url)),
        "parseRemoteSuggestions" => { let r = engines::parse_remote_suggestions(&a[0].to_string()); json!({"queries": r.queries, "sites": r.sites.iter().map(|(u, t)| json!({"url":u,"title":t})).collect::<Vec<_>>()}) }
        "customEnginesFrom" => { let l: Vec<CustomSearchEngine> = a[0].as_array()?.iter().map(|v| serde_json::from_value(v.clone()).ok()).collect::<Option<_>>()?; serde_json::to_value(engines::custom_engines_from(&l)).ok()? }
        "findScope" => scope_out(ss::find_scope(&a0(), &Src::of(&a[1]).get())),
        "offeredSiteSearch" => scope_out(ss::offered_site_search(&a0(), &a1(), &Src::of(&a[2]).get())),
        "scopedSearchUrl" => json!(ss::scoped_search_url(&scope(&a[0])?, &a1(), &engine(&a[2]))),
        "keywordBySpace" => ss::keyword_by_space(&a0(), &a1()).map_or(Value::Null, |k| json!({"keyword":k.keyword,"from":k.from})),
        "customSiteSearchesFrom" => { let l: Vec<_> = a[0].as_array()?.iter().map(|v| serde_json::from_value(v.clone()).ok()).collect::<Option<Vec<CustomSiteSearch>>>()?; Value::Array(ss::custom_site_searches_from(&l).iter().map(site_out).collect()) }
        "withoutEngineShortcuts" => { let l: Vec<_> = arr(&a[0]).iter().map(site).collect(); let es: Vec<_> = engine_list(&a[1]); Value::Array(ss::without_engine_shortcuts(l, es.iter().map(|e| e.keyword.as_str())).iter().map(site_out).collect()) }
        "siteSearchKey" => { let k = match a0().as_str() { "Tab" => ScopeKey::Tab, "Backspace" => ScopeKey::Backspace, _ => return None }; let m = |n: &str| a[1][n] == json!(true); let (sc, of) = (scope(&a[2]["scope"]), scope(&a[2]["offered"])); let (t, c, sf) = (st(&a[2]["typed"]), st(&a[2]["completion"]), st(&a[2]["scopeFrom"]));
            match ss::site_search_key(k, KeyModifiers { shift: m("shiftKey"), alt: m("altKey"), meta: m("metaKey"), ctrl: m("ctrlKey") }, &SiteSearchKeyState { typed: &t, completion: &c, scope: sc.as_ref(), offered: of.as_ref(), scope_from: &sf }) { None => Value::Null, Some(SiteSearchKey::Enter { scope, from }) => json!({"kind":"enter","scope":scope_out(Some(scope)),"from":from}), Some(SiteSearchKey::Leave { text }) => json!({"kind":"leave","text":text}), Some(SiteSearchKey::Accept { text }) => json!({"kind":"accept","text":text}) } }
        "validateSiteSearch" => { let i = &a[0]; let sites: Vec<_> = arr(&a[1]).iter().map(site).collect(); let es: Vec<_> = a.get(2).map(engine_list).unwrap_or_default(); let ig = a.get(3).and_then(s); ss::validate_site_search(&st(&i["name"]), &st(&i["keyword"]), &st(&i["url"]), &st(&i["brandColor"]), &sites, &es, ig.as_deref()).err().map_or(Value::Null, |e| json!(e)) }
        "providerUrl" => json!(pr::provider_url(a[0].as_str())),
        "providerIcon" => json!(pr::provider_icon(a[0].as_str())),
        "providerText" => json!(pr::provider_text(a[0].as_str(), a[1].as_u64()? as usize)),
        "matchProviderRows" => { let r: Vec<_> = arr(&a[0]).iter().map(prow).collect(); Value::Array(pr::match_provider_rows(&r, &a1()).iter().map(prow_out).collect()) }
        "parseProviderReply" => Value::Array(pr::parse_provider_reply(&a[0], a.get(1).and_then(Value::as_str)).iter().map(prow_out).collect()),
        "globalProviderRows" => { let sec: Vec<_> = arr(&a[0]).iter().map(section).collect(); let sh: Vec<_> = arr(&a[1]).iter().map(sug_in).collect::<Option<_>>()?; Value::Array(pr::global_provider_rows(&sec, &sh).iter().map(sug_out).collect()) }
        "providerConfigs" => Value::Array(pr::provider_configs(&a[0]).iter().map(|c| json!({"id":c.id,"title":c.title,"keyword":c.keyword,"global":c.global,"rows":c.rows.iter().map(prow_out).collect::<Vec<_>>(),"url":c.url,"suggest":c.suggest})).collect()),
        "isPublicHost" => json!(pr::is_public_host(&a0())),
        "remoteRequestAllowed" => json!(pr::remote_request_allowed(&a0())),
        "providerApprovalKey" => json!(pr::provider_approval_key(&a[0])),
        "extensionSuggestions" => { let e: Vec<_> = arr(&a[1]).iter().map(ext).collect(); let (r, x) = pr::extension_suggestions(&a0(), &e, a.get(2).and_then(Value::as_u64).unwrap_or(2) as usize); json!({"rows": r.iter().map(sug_out).collect::<Vec<_>>(), "exact": x}) }
        "parseSuggestions" => json!(engines::parse_remote_suggestions(&a[0].to_string()).queries),
        "engineById" => json!(engines::engine_by_id(&engine_list(&a[0]), &a1()).id),
        "pageKey" => json!(sg::page_key(&a0())),
        "suggestionKey" => json!(sug_in(&a[0])?.key()),
        "buildSuggestions" => build(a)?,
        _ => return None,
    })
}
#[test]
fn the_omnibox_answers_the_old_apps_cases_the_same_way() {
    let cases: BTreeMap<String, Vec<(String, Vec<Value>, Value)>> =
        serde_json::from_str(include_str!("old_app_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for (test, (function, args, want)) in cases
        .iter()
        .flat_map(|(test, cases)| cases.iter().map(move |case| (test, case)))
    {
        let mut want = clean(want.clone());
        if let Some(result) = want
            .as_object_mut()
            .filter(|_| function == "buildSuggestions")
        {
            result.entry("via").or_insert_with(|| json!({}));
        }
        let got = run(function, args).map(clean);
        if got.as_ref() != Some(&want) {
            wrong.push(format!(
                "{test}\n  {function}{}\n  want {want}\n  got  {}",
                json!(args),
                got.unwrap_or_else(|| json!("no such function or argument"))
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of the old app's cases changed:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
