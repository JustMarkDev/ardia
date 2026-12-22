use std::sync::Arc;

use ardia_state::model::TabPin;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::{InputEvent as _, TestAppContext};

use super::support::{Browser, InWindow};
use crate::host::UiHost as _;
use crate::primitives::favicon::{Favicon, favicon_of, pinned_site_mark, pinned_tile_face};

#[gpui::test]
fn a_selected_classic_tile_draws_a_one_colour_logo_white_on_its_own_colour(
    cx: &mut TestAppContext,
) {
    const ORANGE_DOT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("interfaceStyle", "classic"),
            from_sync: false,
        },
    );
    let icon_url = "https://claude.ai/favicon.ico";
    let image = crate::primitives::favicon::decode_data_uri(ORANGE_DOT).expect("a png");
    browser.host.set_favicon_image(icon_url, image);
    let one_colour = browser.new_tab(cx, "https://claude.ai/");
    let other = browser.new_tab(cx, "https://example.org/");
    for tab in [&one_colour, &other] {
        browser.act(
            cx,
            ardia_state::Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.act(
        cx,
        ardia_state::Action::UpdatePage {
            tab: one_colour.clone(),
            update: ardia_state::PageUpdate {
                favicon: Some(Some(icon_url.to_owned())),
                ..Default::default()
            },
        },
    );
    browser.host.set_icon_theme(
        one_colour.clone(),
        ardia_theme::IconTheme::Template {
            mean: ardia_theme::RgbaColor::hex(0xD97757),
            spread: 0.01,
        },
    );
    browser.act(cx, ardia_state::Action::ActivateTab { tab: other });
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tile-white-glyph").is_none(),
        "an unselected tile keeps its logo's own colours"
    );
    browser.act(cx, ardia_state::Action::ActivateTab { tab: one_colour });
    browser.settle_tiles(cx);
    assert!(
        !browser.view(cx, |view| view.look.glass),
        "the window is classic"
    );
    assert!(
        browser.bounds(cx, "tile-white-glyph").is_some(),
        "the selected classic tile fills with the logo's colour, so the logo is drawn white on it"
    );
}

#[test]
fn a_white_glyph_keeps_the_logo_shape_and_drops_its_colour() {
    let mut logo = image::RgbaImage::new(2, 1);
    logo.put_pixel(0, 0, image::Rgba([217, 119, 87, 255]));
    logo.put_pixel(1, 0, image::Rgba([217, 119, 87, 40]));
    let image = crate::primitives::favicon::favicon_from_rgba(logo);
    let white = crate::primitives::favicon::white_glyph_image(&image).unwrap();
    assert_eq!(
        white.as_bytes(0).unwrap(),
        &[255, 255, 255, 255, 255, 255, 255, 40]
    );
}

const CALENDAR: &str = "https://calendar.google.com/";
const CALENDAR_WEEK: &str = "https://calendar.google.com/calendar/u/0/r/week";
const CALENDAR_ICON: &str = "https://calendar.google.com/googlecalendar/images/calendar_11.ico";
const CALENDAR_TODAY_ICON: &str =
    "https://calendar.google.com/googlecalendar/images/calendar_12.ico";
const SIGN_IN: &str = "https://accounts.google.com/v3/signin/identifier?continue=https%3A%2F%2Fcalendar.google.com%2F";
const SIGN_IN_ICON: &str = "https://accounts.google.com/favicon.ico";
const GMAIL: &str = "https://mail.google.com/mail/u/0/";

fn flat_icon(rgb: [u8; 3]) -> Arc<gpui::RenderImage> {
    crate::primitives::favicon::favicon_from_rgba(image::RgbaImage::from_pixel(
        16,
        16,
        image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
    ))
}

fn blurred() -> ardia_theme::IconTheme {
    ardia_theme::IconTheme::Blur {
        mean: ardia_theme::RgbaColor::new(0.4, 0.5, 0.6, 1.0),
        spread: 0.2,
    }
}

fn commit(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, url: &str) {
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            url: Some(url.to_owned()),
            ..Default::default()
        },
    );
}

fn icon_arrives(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, icon: &str) {
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            favicon: Some(Some(icon.to_owned())),
            ..Default::default()
        },
    );
}

fn home_without_an_icon(tab: &TabId, url: &str) -> Action {
    Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(url.to_owned()),
            favicon: Some(None),
            ..Default::default()
        },
    }
}

fn pin_tile(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.set_pin(cx, tab, Some(TabPin::TILE));
    browser.host.set_icon_theme(tab.clone(), blurred());
}

fn selected_tile_face(browser: &Browser, cx: &mut TestAppContext) -> Favicon {
    browser.redraw(cx);
    browser
        .host
        .pinned_backdrop_asks()
        .last()
        .expect("the selected Top App asks for the backdrop of the icon it draws")
        .0
        .clone()
}

fn resting_tile_face(browser: &Browser, cx: &mut TestAppContext) -> Favicon {
    browser.redraw(cx);
    browser
        .host
        .pinned_backdrop_warms()
        .last()
        .expect("a resting Top App warms the backdrop of the icon it draws")
        .0
        .clone()
}

fn plugin_list_face(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Favicon {
    browser.redraw(cx);
    let state = browser.state();
    let tab = state.tab(tab.as_str()).unwrap();
    let (home, shown) = (tab.pinned_url.as_deref().unwrap(), tab.favicon.as_deref());
    pinned_site_mark(tab.id.as_str(), home, &tab.url, shown, None)
        .unwrap_or_else(|| favicon_of(&tab.url, shown, None, ""))
}

#[gpui::test]
fn a_redirected_tile_keeps_its_icon_across_a_restart(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    browser.act(cx, Action::ToggleReopenAtPinnedUrl { tab: tile.clone() });
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);

    let browser = browser.reopened(cx);
    let restored = browser.state().tabs[&tile].clone();
    assert_eq!(restored.reopen_at_pinned_url, Some(false));
    assert_eq!(restored.url, SIGN_IN);
    assert_eq!(restored.favicon.as_deref(), Some(SIGN_IN_ICON));
    let cold_face =
        std::thread::spawn(move || pinned_tile_face(&restored).and_then(|face| face.icon))
            .join()
            .unwrap();
    assert_eq!(cold_face.as_deref(), Some(CALENDAR_ICON));
}

#[gpui::test]
fn a_redirected_tile_keeps_its_icon_before_the_first_draw(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let calendar = flat_icon([66, 133, 244]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, calendar.clone());
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, flat_icon([234, 67, 53]));
    let tile = browser.dispatch_new_tab(CALENDAR);
    browser.host.set_icon_theme(tile.clone(), blurred());
    let store = browser.host.store();
    store
        .dispatch(Action::SetPin {
            tab: tile.clone(),
            pin: Some(TabPin::TILE),
        })
        .unwrap();
    for (url, icon) in [(CALENDAR, CALENDAR_ICON), (SIGN_IN, SIGN_IN_ICON)] {
        store
            .dispatch(Action::UpdatePage {
                tab: tile.clone(),
                update: PageUpdate {
                    url: Some(url.to_owned()),
                    favicon: Some(Some(icon.to_owned())),
                    ..Default::default()
                },
            })
            .unwrap();
    }
    assert_eq!(selected_tile_face(&browser, cx), Favicon::Image(calendar));
}

#[gpui::test]
fn a_redirected_tile_does_not_learn_a_carried_sign_in_icon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tile = browser.new_tab(cx, CALENDAR);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    pin_tile(&browser, cx, &tile);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    commit(&browser, cx, &tile, CALENDAR_WEEK);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    let state = browser.state();
    let face = pinned_tile_face(&state.tabs[&tile]).unwrap();
    assert_eq!(face.icon.as_deref(), Some(CALENDAR_ICON));
}

#[gpui::test]
fn a_loaded_top_app_follows_badge_swaps_and_an_explicit_clear(cx: &mut TestAppContext) {
    use crate::primitives::favicon::{cached_data_uri, prime_data_uri};

    let browser = Browser::open(cx);
    let page = "https://chat.google.com/";
    let normal = "https://chat.google.com/favicon.ico";
    let badge = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16'%3E%3Ccircle cx='8' cy='8' r='7' fill='red'/%3E%3C/svg%3E";
    prime_data_uri(badge);
    let unread = cached_data_uri(badge).unwrap();
    let plain = flat_icon([30, 160, 90]);
    browser.host.set_favicon_image(normal, Arc::clone(&plain));
    browser.host.set_page_favicon(page, Arc::clone(&unread));
    let tile = browser.new_tab(cx, page);
    pin_tile(&browser, cx, &tile);
    browser.activate_tab(cx, &tile);
    let state = browser.state();
    let navigation = state.tab(tile.as_str()).unwrap().page.navigation_seq();
    for (icon, expected) in [
        (Some(normal), Favicon::Image(Arc::clone(&plain))),
        (Some(badge), Favicon::Image(Arc::clone(&unread))),
        (Some(normal), Favicon::Image(plain)),
        (Some(badge), Favicon::Image(unread)),
        (None, favicon_of(page, None, None, "")),
    ] {
        browser.update_page(
            cx,
            &tile,
            PageUpdate {
                favicon: Some(icon.map(str::to_owned)),
                favicon_navigation: navigation,
                ..Default::default()
            },
        );
        assert!(browser.state().tab(tile.as_str()).unwrap().page.has_page());
        assert_eq!(selected_tile_face(&browser, cx), expected);
    }
}

#[gpui::test]
fn a_cleared_top_app_keeps_its_home_mark_during_sign_in(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let badge = flat_icon([217, 48, 37]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, Arc::clone(&badge));
    browser.host.set_page_favicon(CALENDAR, Arc::clone(&badge));
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, flat_icon([66, 133, 244]));
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    browser.activate_tab(cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    assert_eq!(selected_tile_face(&browser, cx), Favicon::Image(badge));
    let state = browser.state();
    let navigation = state.tab(tile.as_str()).unwrap().page.navigation_seq();
    browser.update_page(
        cx,
        &tile,
        PageUpdate {
            favicon: Some(None),
            favicon_navigation: navigation,
            ..Default::default()
        },
    );
    let home = favicon_of(CALENDAR, None, None, "");
    assert_eq!(selected_tile_face(&browser, cx), home);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(selected_tile_face(&browser, cx), home);
}

#[gpui::test]
fn a_top_app_sent_to_a_sign_in_host_keeps_its_pinned_sites_icon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let calendar = flat_icon([66, 133, 244]);
    let today = flat_icon([52, 168, 83]);
    let google = flat_icon([234, 67, 53]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, Arc::clone(&calendar));
    browser
        .host
        .set_favicon_image(CALENDAR_TODAY_ICON, Arc::clone(&today));
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, Arc::clone(&google));
    let other = browser.new_tab(cx, "https://example.org/");
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.activate_tab(cx, &tile);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&calendar))
    );

    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&calendar)),
        "the open tile keeps the pinned site's icon while its tab is on the sign-in host"
    );
    browser.activate_tab(cx, &other);
    assert_eq!(
        resting_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&calendar)),
        "a resting tile left on the sign-in host keeps the pinned site's icon too"
    );

    browser.activate_tab(cx, &tile);
    browser.act(cx, home_without_an_icon(&tile, CALENDAR_WEEK));
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&calendar)),
        "while the pinned site's page has no icon yet, the tile keeps the remembered one"
    );
    icon_arrives(&browser, cx, &tile, CALENDAR_TODAY_ICON);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&today)),
        "a new icon from the pinned site's own host shows on the tile"
    );
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(today),
        "leaving again keeps the pinned site's latest icon"
    );
}

#[gpui::test]
fn a_pinned_sheet_shows_the_open_document_and_its_own_icon_everywhere_else(
    cx: &mut TestAppContext,
) {
    const SHEET: &str = "https://docs.google.com/spreadsheets/d/1/edit";
    const DOCUMENT: &str = "https://docs.google.com/document/d/2/edit";
    const SHEET_ICON: &str = "https://static.example/sheet.png";
    const DOCUMENT_ICON: &str = "https://static.example/document.png";
    let browser = Browser::open(cx);
    let sheet = flat_icon([52, 168, 83]);
    let document = flat_icon([66, 133, 244]);
    for (icon, image) in [
        (SHEET_ICON, &sheet),
        (DOCUMENT_ICON, &document),
        (SIGN_IN_ICON, &flat_icon([234, 67, 53])),
    ] {
        browser.host.set_favicon_image(icon, Arc::clone(image));
    }
    let other = browser.new_tab(cx, "https://example.org/");
    let tile = browser.new_tab(cx, SHEET);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, SHEET_ICON);
    browser.activate_tab(cx, &tile);
    let sheet = Favicon::Image(sheet);
    let document = Favicon::Image(document);
    assert_eq!(selected_tile_face(&browser, cx), sheet);

    commit(&browser, cx, &tile, DOCUMENT);
    assert_eq!(selected_tile_face(&browser, cx), sheet, "until it reports");
    icon_arrives(&browser, cx, &tile, DOCUMENT_ICON);
    assert_eq!(selected_tile_face(&browser, cx), document);
    browser.activate_tab(cx, &other);
    assert_eq!(resting_tile_face(&browser, cx), document, "at rest too");

    browser.activate_tab(cx, &tile);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(selected_tile_face(&browser, cx), sheet, "on another host");
    commit(&browser, cx, &tile, SHEET);
    assert_eq!(selected_tile_face(&browser, cx), sheet, "back home");
}

#[gpui::test]
fn a_document_without_an_icon_draws_the_pinned_sites_plain_mark(cx: &mut TestAppContext) {
    const SHEET: &str = "https://docs.google.com/spreadsheets/d/1/edit";
    const DOCUMENT: &str = "https://docs.google.com/document/d/2/edit";
    const SHEET_ICON: &str = "https://static.example/sheet.png";
    let browser = Browser::open(cx);
    browser
        .host
        .set_favicon_image(SHEET_ICON, flat_icon([52, 168, 83]));
    let tile = browser.new_tab(cx, SHEET);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, SHEET_ICON);
    browser.activate_tab(cx, &tile);
    commit(&browser, cx, &tile, DOCUMENT);
    let state = browser.state();
    let cleared = PageUpdate {
        favicon: Some(None),
        favicon_navigation: state.tab(tile.as_str()).unwrap().page.navigation_seq(),
        ..Default::default()
    };
    browser.update_page(cx, &tile, cleared);
    assert!(
        browser
            .state()
            .tab(tile.as_str())
            .unwrap()
            .favicon_cleared()
    );
    let plain = favicon_of(SHEET, None, None, "");
    assert_eq!(selected_tile_face(&browser, cx), plain);
    assert_eq!(plugin_list_face(&browser, cx, &tile), plain);
}

#[gpui::test]
fn a_plugin_list_shows_the_pinned_sheets_icon_after_a_document(cx: &mut TestAppContext) {
    const SHEET: &str = "https://docs.google.com/spreadsheets/d/1/edit";
    const DOCUMENT: &str = "https://docs.google.com/document/d/2/edit";
    const SHEET_ICON: &str = "https://static.example/sheet.png";
    const DOCUMENT_ICON: &str = "https://static.example/document.png";
    let browser = Browser::open(cx);
    let tile = browser.new_tab(cx, SHEET);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, SHEET_ICON);
    browser.activate_tab(cx, &tile);
    let sheet = favicon_of(SHEET, Some(SHEET_ICON), None, "");
    assert_eq!(plugin_list_face(&browser, cx, &tile), sheet);

    commit(&browser, cx, &tile, DOCUMENT);
    icon_arrives(&browser, cx, &tile, DOCUMENT_ICON);
    let document = favicon_of(DOCUMENT, Some(DOCUMENT_ICON), None, "");
    assert_eq!(plugin_list_face(&browser, cx, &tile), document);

    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(plugin_list_face(&browser, cx, &tile), sheet, "signed out");

    commit(&browser, cx, &tile, DOCUMENT);
    icon_arrives(&browser, cx, &tile, DOCUMENT_ICON);
    browser.act(cx, Action::ReturnToPinnedUrl { tab: tile.clone() });
    assert_eq!(plugin_list_face(&browser, cx, &tile), sheet, "back home");
}

#[gpui::test]
fn a_pinned_chat_shows_the_unread_badge_of_another_channel(cx: &mut TestAppContext) {
    const PINNED: &str = "https://chat.example/client/T1/C1";
    const OPENED: &str = "https://chat.example/client/T1/C2";
    const PLAIN: &str = "https://chat.example/plain.png";
    const UNREAD: &str = "https://chat.example/unread.png";
    let browser = Browser::open(cx);
    let unread = flat_icon([217, 48, 37]);
    browser
        .host
        .set_favicon_image(PLAIN, flat_icon([97, 31, 105]));
    browser.host.set_favicon_image(UNREAD, Arc::clone(&unread));
    let tile = browser.new_tab(cx, PINNED);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, PLAIN);
    browser.activate_tab(cx, &tile);
    commit(&browser, cx, &tile, OPENED);
    icon_arrives(&browser, cx, &tile, UNREAD);
    assert_eq!(selected_tile_face(&browser, cx), Favicon::Image(unread));
}

#[gpui::test]
fn a_fresh_home_icon_counts_even_when_it_matches_the_sign_in_icon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let calendar = flat_icon([66, 133, 244]);
    let google = flat_icon([234, 67, 53]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, Arc::clone(&calendar));
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, Arc::clone(&google));
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.activate_tab(cx, &tile);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(Arc::clone(&calendar))
    );
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    browser.act(cx, home_without_an_icon(&tile, CALENDAR_WEEK));
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(calendar),
        "back home with the icon cleared, the tile keeps the remembered one"
    );
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(google),
        "an icon the pinned site sends after the clear is its own, even at the sign-in icon's address"
    );
}

#[gpui::test]
fn a_fresh_home_icon_sent_in_the_same_pump_as_the_clear_shows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let google = flat_icon([234, 67, 53]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, flat_icon([66, 133, 244]));
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, Arc::clone(&google));
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.activate_tab(cx, &tile);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    browser.redraw(cx);
    let store = browser.host.store();
    store
        .dispatch(home_without_an_icon(&tile, CALENDAR_WEEK))
        .expect("the tab comes home");
    store
        .dispatch(Action::UpdatePage {
            tab: tile.clone(),
            update: PageUpdate {
                favicon: Some(Some(SIGN_IN_ICON.to_owned())),
                ..Default::default()
            },
        })
        .expect("the pinned site sends its icon");
    assert_eq!(
        selected_tile_face(&browser, cx),
        Favicon::Image(google),
        "a home icon that arrives before any draw sees the clear is still the pinned site's own"
    );
}

#[gpui::test]
fn a_redirected_top_app_whose_icon_is_not_downloaded_draws_its_pinned_sites_mark(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let calendar = flat_icon([66, 133, 244]);
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, flat_icon([234, 67, 53]));
    let other = browser.new_tab(cx, "https://example.org/");
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.activate_tab(cx, &other);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    assert_eq!(
        resting_tile_face(&browser, cx),
        favicon_of(CALENDAR, None, None, ""),
        "with the pinned site's icon not downloaded, the tile shows that site's own mark, not the sign-in icon"
    );
    browser
        .host
        .set_page_favicon(CALENDAR, Arc::clone(&calendar));
    assert_eq!(
        resting_tile_face(&browser, cx),
        Favicon::Image(calendar),
        "the pinned page's stored icon is used once it is known"
    );
}

#[gpui::test]
fn a_top_app_never_seen_on_its_pinned_host_keeps_the_page_icon(cx: &mut TestAppContext) {
    const GMAIL_SHORT: &str = "https://gmail.com/";
    const GMAIL_ICON: &str =
        "https://ssl.gstatic.com/ui/v1/icons/mail/rfr/unreadcountfavicon/3/12_2x.png";
    let browser = Browser::open(cx);
    let unread = flat_icon([217, 48, 37]);
    browser
        .host
        .set_favicon_image(GMAIL_ICON, Arc::clone(&unread));
    let other = browser.new_tab(cx, "https://example.org/");
    let tile = browser.new_tab(cx, GMAIL);
    icon_arrives(&browser, cx, &tile, GMAIL_ICON);
    pin_tile(&browser, cx, &tile);
    browser.act(
        cx,
        Action::SetPinnedUrl {
            tab: tile.clone(),
            url: Some(GMAIL_SHORT.to_owned()),
        },
    );
    browser.activate_tab(cx, &other);
    assert_eq!(
        resting_tile_face(&browser, cx),
        Favicon::Image(unread),
        "a pin whose address always lands on another host keeps that page's live icon"
    );
}

#[gpui::test]
fn only_a_top_app_trades_the_live_page_icon_for_its_pinned_sites(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let row = browser.new_tab(cx, CALENDAR);
    browser.set_pin(cx, &row, Some(TabPin::Row));
    let loose = browser.new_tab(cx, CALENDAR);
    for tab in [&row, &loose] {
        icon_arrives(&browser, cx, tab, CALENDAR_ICON);
        commit(&browser, cx, tab, SIGN_IN);
        icon_arrives(&browser, cx, tab, SIGN_IN_ICON);
    }
    let state = browser.state();
    for tab in [&row, &loose] {
        assert_eq!(
            pinned_tile_face(state.tab(tab.as_str()).expect("the tab is open")),
            None,
            "pinned rows and unpinned tabs keep showing the page they are on"
        );
    }
}

fn dragged_icon(browser: &Browser, cx: &mut TestAppContext, selector: &str) -> Favicon {
    let at = browser
        .drawn(cx, Box::leak(selector.to_owned().into_boxed_str()))
        .center();
    let below = gpui::point(at.x, at.y + gpui::px(120.));
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::MouseDownEvent {
                position: at,
                button: gpui::MouseButton::Left,
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            gpui::MouseMoveEvent {
                position: below,
                pressed_button: Some(gpui::MouseButton::Left),
                modifiers: gpui::Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        let icon = cx
            .active_drag_value::<crate::window::chrome::TabDrag>()
            .map(|drag| drag.favicon.clone())
            .expect("the tile is being dragged");
        window.dispatch_event(
            gpui::MouseUpEvent {
                position: below,
                button: gpui::MouseButton::Left,
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        icon
    })
}

#[gpui::test]
fn a_dragged_redirected_top_app_carries_its_pinned_sites_icon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let calendar = flat_icon([66, 133, 244]);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, Arc::clone(&calendar));
    browser
        .host
        .set_favicon_image(SIGN_IN_ICON, flat_icon([234, 67, 53]));
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.redraw(cx);
    commit(&browser, cx, &tile, SIGN_IN);
    icon_arrives(&browser, cx, &tile, SIGN_IN_ICON);
    browser.redraw(cx);
    assert_eq!(
        dragged_icon(&browser, cx, &format!("tile:{}", tile.as_str())),
        Favicon::Image(Arc::clone(&calendar)),
        "a sidebar tile dragged out keeps its pinned site's icon"
    );
    browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
    browser.redraw(cx);
    assert_eq!(
        dragged_icon(&browser, cx, &format!("strip-pin:{}", tile.as_str())),
        Favicon::Image(calendar),
        "a top strip tile dragged below the strip keeps its pinned site's icon"
    );
}

#[gpui::test]
fn a_tile_re_pinned_away_and_back_forgets_its_old_sites_icon(cx: &mut TestAppContext) {
    const NOTES: &str = "https://notes.example/";
    let browser = Browser::open(cx);
    browser
        .host
        .set_favicon_image(CALENDAR_ICON, flat_icon([66, 133, 244]));
    let tile = browser.new_tab(cx, CALENDAR);
    pin_tile(&browser, cx, &tile);
    icon_arrives(&browser, cx, &tile, CALENDAR_ICON);
    browser.activate_tab(cx, &tile);
    browser.redraw(cx);
    browser.update_page(
        cx,
        &tile,
        PageUpdate {
            url: Some(NOTES.to_owned()),
            favicon: Some(None),
            ..Default::default()
        },
    );
    browser.act(
        cx,
        Action::SetPinnedUrl {
            tab: tile.clone(),
            url: Some(NOTES.to_owned()),
        },
    );
    browser.redraw(cx);
    browser.act(
        cx,
        Action::SetPinnedUrl {
            tab: tile.clone(),
            url: Some(CALENDAR.to_owned()),
        },
    );
    assert_eq!(
        selected_tile_face(&browser, cx),
        favicon_of(NOTES, None, None, ""),
        "a tile re-pinned to another site and back draws the page it is on, not the first site's old icon"
    );
}

#[gpui::test]
fn a_letter_top_app_names_its_pinned_site_while_its_tab_signs_in_elsewhere(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tile = browser.new_tab(cx, "https://www.notion.so/");
    pin_tile(&browser, cx, &tile);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("minimalismMode", true)
            .set("minimalismPinnedIcons", "letters"),
    );
    browser.update_page(
        cx,
        &tile,
        PageUpdate {
            url: Some(SIGN_IN.to_owned()),
            title: Some("Sign in - Google Accounts".to_owned()),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tile-letter-face:N").is_some()
            && browser.bounds(cx, "tile-letter-face:G").is_none(),
        "the sidebar's Top App keeps the pinned site's letter while its tab is on the sign-in site"
    );
    browser.keys(cx, "shift-cmd-s");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-strip").is_some() && browser.bounds(cx, "sidebar").is_none(),
        "the tabs moved to the top strip"
    );
    assert!(
        browser
            .bounds(cx, super::support::tab_selector("strip-pin-letters", &tile))
            .is_some()
            && browser.bounds(cx, "tile-letter-face:N").is_some()
            && browser.bounds(cx, "tile-letter-face:G").is_none(),
        "the top strip's dock keeps the pinned site's letter too"
    );
    super::support::send_msg(&browser, cx, crate::msg::Msg::TileLetters(Some(tile)));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tile-letters-site:N").is_some(),
        "the letter editor offers the pinned site's letter"
    );
}
