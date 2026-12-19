import ArdiaShell
import Foundation

nonisolated enum BlockingCategoryKind: Equatable, Sendable {
  case ads
  case trackers
  case cookieBanners

  static func of(listId: String) -> Self {
    let lower = listId.lowercased()
    if lower.contains("cookie") || lower == "annoyances-cookies" {
      return .cookieBanners
    }
    if lower.contains("privacy") || lower.contains("tracker") {
      return .trackers
    }
    return .ads
  }
}

nonisolated enum BuiltInBlockRules {
  static let adsId = "builtin-ads"
  static let trackersId = "builtin-trackers"
  static let cookieBannersId = "builtin-cookie-banners"

  static let ads = """
  ||pagead2.googlesyndication.com^
  ||tpc.googlesyndication.com^
  ||googleadservices.com^
  ||adservice.google.com^
  ||securepubads.g.doubleclick.net^
  ||amazon-adsystem.com^
  ||cdn.taboola.com^
  ||trc.taboola.com^
  ||widgets.outbrain.com^
  ||static.criteo.net^
  ||gum.criteo.com^
  ||ads.pubmatic.com^
  ||fastlane.rubiconproject.com^
  ||ib.adnxs.com^
  ||ad.doubleclick.net^
  """

  static let trackers = """
  ||google-analytics.com^
  ||ssl.google-analytics.com^
  ||region1.google-analytics.com^
  ||googletagmanager.com^
  ||connect.facebook.net^
  ||sb.scorecardresearch.com^
  ||static.hotjar.com^
  ||script.hotjar.com^
  ||cdn.mxpnl.com^
  ||cdn.segment.com^
  ||analytics.tiktok.com^
  ||snap.licdn.com^
  ||px.ads.linkedin.com^
  ||bat.bing.com^
  """

  static let cookieBanners = """
  ||cdn.cookielaw.org^
  ||geolocation.onetrust.com^
  ||consent.cookiebot.com^
  ||consentcdn.cookiebot.com^
  ||consent.trustarc.com^
  ||cdn.privacy-mgmt.com^
  ||sdk.privacy-center.org^
  ||cmp.osano.com^
  ||cdn-cookieyes.com^
  ||app.usercentrics.eu^
  ||web.cmp.usercentrics.eu^
  ||fundingchoicesmessages.google.com^
  ||quantcast.mgr.consensu.org^
  ||cdn.iubenda.com/cs/^
  ||consentmanager.net^
  ||cdn.consentmanager.net^
  """

  static func inputs(
    bundled: [String],
    selected: Set<String>,
    adsEnabled: Bool,
    trackersEnabled: Bool,
    cookieBannersEnabled: Bool
  ) -> [CoreFilterList] {
    var result: [CoreFilterList] = []
    var coveredAds = false
    var coveredTrackers = false
    var coveredCookieBanners = false
    for id in bundled where selected.contains(id) {
      switch BlockingCategoryKind.of(listId: id) {
      case .ads:
        guard adsEnabled else { continue }
        coveredAds = true
      case .trackers:
        guard trackersEnabled else { continue }
        coveredTrackers = true
      case .cookieBanners:
        guard cookieBannersEnabled else { continue }
        coveredCookieBanners = true
      }
      result.append(CoreFilterList(id: id, source: .bundled))
    }
    if adsEnabled, !coveredAds {
      result.append(CoreFilterList(id: adsId, source: .filters(text: ads)))
    }
    if trackersEnabled, !coveredTrackers {
      result.append(CoreFilterList(id: trackersId, source: .filters(text: trackers)))
    }
    if cookieBannersEnabled, !coveredCookieBanners {
      result.append(CoreFilterList(id: cookieBannersId, source: .filters(text: cookieBanners)))
    }
    return result
  }
}
