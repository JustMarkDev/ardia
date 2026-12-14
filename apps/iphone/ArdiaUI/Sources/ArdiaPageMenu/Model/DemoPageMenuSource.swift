import ArdiaShell
import Foundation
import Observation

@Observable
public final class DemoPageMenuSource: PageMenuSource {
  public var facts: PageMenuFacts?
  public private(set) var performed: [PageMenuAction] = []

  public init(facts: PageMenuFacts? = DemoPageMenuSource.sintra) {
    self.facts = facts
  }

  public func perform(_ action: PageMenuAction) {
    performed.append(action)
    guard var next = facts else { return }
    switch action {
    case .setBlockers(let on): next.blockersOn = on
    case .translate: next.translateAsks = next.isPrivate
    case .setNightShade(let on): next.site.nightShade = on
    case .setZoom(let percent): next.site.zoomPercent = percent
    case .setDesktopSite(let on): next.site.desktopSite = on
    case .revoke(let kind): next.site.permissions.removeAll { $0 == kind }
    case .toggleReadingList:
      if case .offered(let isSaved) = next.readingList { next.readingList = .offered(isSaved: !isSaved) }
    case .showHiddenItems: next.hiddenItemCount = 0
    case .togglePin:
      if case .paired(let devices, _) = next.sync { next.sync = .paired(devices: devices, isPinned: true) }
    default: break
    }
    facts = next
  }

  public static let sintra = PageMenuFacts(
    url: "https://en.wikipedia.org/wiki/Sintra",
    title: "Sintra - Wikipedia",
    isWebPage: true,
    canGoBack: true,
    blockersOn: true,
    translateOffered: true,
    sync: .paired(devices: [SendDevice(id: "mac", name: "MacBook Pro", kind: .mac)], isPinned: false),
    site: SiteFacts(host: "en.wikipedia.org", zoomPercent: 125, permissions: [.camera, .location])
  )

  public static func facts(named name: String) -> PageMenuFacts? {
    var facts = sintra
    switch name {
    case "loading": facts.isLoading = true
    case "app": facts.hasApp = true
    case "private":
      facts.isPrivate = true
      facts.site.permissions = []
    case "devices":
      facts.sync = .paired(devices: [SendDevice(id: "mac", name: "MacBook Pro", kind: .mac), SendDevice(id: "imac", name: "iMac", kind: .mac)], isPinned: true)
    case "everything":
      facts.summarizeOffered = true
      facts.offersPasswords = true
      facts.shareOffersPrint = false
      facts.canAddToHomeScreen = true
      facts.canPrint = true
      facts.offersDefaultBrowser = true
      facts.blockedCount = 14
      facts.translateLanguage = "English"
      facts.canHideItems = true
      facts.hiddenItemCount = 3
      facts.readingList = .offered(isSaved: false)
    case "start":
      facts = PageMenuFacts(url: "", title: "Start Page", isWebPage: false, sync: .notPaired, site: SiteFacts(host: ""))
    default: break
    }
    return facts
  }
}
