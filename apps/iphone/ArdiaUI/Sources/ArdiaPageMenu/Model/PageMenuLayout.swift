import ArdiaDesign
import ArdiaShell
import CoreGraphics
import Foundation

nonisolated public enum PageMenuLayout {
  public static let padding: CGFloat = Spacing.small
  public static let spacing: CGFloat = Spacing.small
  public static let sheetCorner: CGFloat = Radius.sheet
  public static let groupCorner: CGFloat = Radius.card
  public static let tileCorner: CGFloat = Radius.card
  public static let capsuleTopCorner: CGFloat = Radius.concentric(outer: Radius.sheet, inset: Spacing.small)
  static let captionPointSize: CGFloat = 12
  static let characterWidth: CGFloat = 0.55

  public static func tileColumns(available: CGFloat, captions: [String], fontScale: CGFloat) -> Int {
    for columns in [4, 2] {
      let width = (available - spacing * CGFloat(columns - 1)) / CGFloat(columns)
      if captions.allSatisfy({ fits($0, width: width, fontScale: fontScale) }) { return columns }
    }
    return 1
  }

  static func fits(_ caption: String, width: CGFloat, fontScale: CGFloat) -> Bool {
    let perCharacter = characterWidth * captionPointSize * max(fontScale, 0.1)
    let space = perCharacter
    var lines = 1
    var lineWidth: CGFloat = 0
    for word in caption.split(separator: " ") {
      let wordWidth = CGFloat(word.count) * perCharacter
      if wordWidth > width { return false }
      if lineWidth == 0 {
        lineWidth = wordWidth
      } else if lineWidth + space + wordWidth <= width {
        lineWidth += space + wordWidth
      } else {
        lines += 1
        lineWidth = wordWidth
      }
    }
    return lines <= 2
  }

  public static func groups(for facts: PageMenuFacts) -> [[PageMenuRow]] {
    guard facts.isWebPage else { return [] }
    var rows: [PageMenuRow] = []
    if facts.offersPasswords { rows.append(.fillPassword) }
    if facts.hasApp { rows.append(.openInApp) }
    if facts.offersDefaultBrowser { rows.append(.openInDefaultBrowser) }
    if facts.summarizeOffered, !facts.isLoading { rows.append(.summarize) }
    if !facts.isPrivate, case .paired(let devices, _) = facts.sync {
      if devices.count == 1, let only = devices.first {
        rows.append(.sendTo(only))
      } else if devices.count > 1 {
        rows.append(.sendToDevices(devices))
      }
    }
    if !facts.isPrivate, case .offered(let isSaved) = facts.readingList { rows.append(.readingList(isSaved: isSaved)) }
    if facts.translateOffered { rows.append(.translate(language: facts.translateLanguage)) }
    if facts.canPrint, !facts.shareOffersPrint { rows.append(.print) }
    if !facts.isPrivate, !facts.isLoading, facts.canAddToHomeScreen { rows.append(.addToHomeScreen) }
    if facts.canHideItems { rows.append(.hideDistractingItems) }
    if facts.hiddenItemCount > 0 { rows.append(.showHiddenItems(count: facts.hiddenItemCount)) }
    rows.append(.siteSettings)
    return [rows]
  }

  public static func fitting(_ facts: PageMenuFacts, isDuo: Bool) -> PageMenuFacts {
    guard isDuo else { return facts }
    var fitted = facts
    fitted.canHideItems = false
    return fitted
  }

  public static func showsPin(_ facts: PageMenuFacts) -> Bool {
    facts.sync != .notOffered
  }

  public static func pinEnabled(_ facts: PageMenuFacts) -> Bool {
    facts.isWebPage && !facts.isPrivate
  }

  public static func isPinned(_ facts: PageMenuFacts) -> Bool {
    if case .paired(_, let pinned) = facts.sync { return pinned }
    return false
  }

  public static func closesMenu(_ action: PageMenuAction) -> Bool {
    switch action {
    case .stop, .copyLink, .togglePin, .setNightShade, .setZoom, .revoke, .toggleReadingList: false
    case .back, .forward, .reload, .editAddress, .reader, .find, .share, .summarize, .send, .setBlockers, .fillPassword,
      .translate, .print, .addToHomeScreen, .openInApp, .openInDefaultBrowser, .setDesktopSite, .allSiteSettings,
      .hideDistractingItems, .showHiddenItems:
      true
    }
  }

  public static func runsAfterDismissal(_ action: PageMenuAction) -> Bool {
    switch action {
    case .reader, .find, .share, .print, .summarize, .fillPassword, .editAddress, .allSiteSettings, .addToHomeScreen,
      .hideDistractingItems:
      true
    default: false
    }
  }

  public static func titleParts(url: String, title: String, isWebPage: Bool) -> (host: String, rest: String) {
    guard isWebPage, let components = URLComponents(string: url), let host = components.host, !host.isEmpty else {
      return (title.isEmpty ? url : title, "")
    }
    var rest = components.percentEncodedPath
    if let query = components.percentEncodedQuery, !query.isEmpty { rest += "?" + query }
    if rest == "/" { rest = "" }
    return (host, rest)
  }

  public static func nextZoom(_ percent: Int, steps: [Int], up: Bool) -> Int {
    let sorted = steps.sorted()
    if up { return sorted.first { $0 > percent } ?? sorted.last ?? percent }
    return sorted.last { $0 < percent } ?? sorted.first ?? percent
  }

  public static func pinFeedback(wasPinned: Bool) -> String {
    wasPinned ? String(localized: "Already Pinned to Mac") : String(localized: "Pinned to Mac")
  }

  public static func readingListFeedback(wasSaved: Bool) -> String {
    wasSaved ? String(localized: "Removed from Reading List") : String(localized: "Saved to Reading List")
  }

  public static func isSavedForLater(_ facts: PageMenuFacts) -> Bool {
    if case .offered(let isSaved) = facts.readingList { return isSaved }
    return false
  }

  public static func pinNeedsSync(_ facts: PageMenuFacts) -> Bool {
    facts.sync == .notPaired
  }

  public static let copiedFeedback = String(localized: "Copied Link")
  public static let feedbackDuration: Duration = .milliseconds(1000)
  public static let heldSwitchDuration: Duration = .milliseconds(2500)
}
