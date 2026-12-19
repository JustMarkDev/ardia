import ArdiaDesign
import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

@Observable
public final class PageState {
  public internal(set) var tabID: String
  public let isPrivate: Bool

  public internal(set) var url: URL?
  public internal(set) var title = ""
  public internal(set) var security: PageSecurity = .none
  public internal(set) var isLoading = false
  public internal(set) var progress = 0.0
  public internal(set) var loadGeneration = 0
  public internal(set) var canGoBack = false
  public internal(set) var canGoForward = false
  public internal(set) var failure: PageFailure?
  public internal(set) var isRetrying = false
  public internal(set) var isFullscreen = false
  public internal(set) var scrollDirection: ScrollDirection = .up
  public internal(set) var tone: PageTone?
  public internal(set) var themeColor: RGB?
  public internal(set) var backgroundColor: RGB?
  public var isNightShadeActive = false
  public internal(set) var hasPainted = false
  public internal(set) var isOnScreen = false
  public internal(set) var isFindPresented = false
  public internal(set) var media: MediaReport?
  var videoDeparture = VideoDeparture.inline
  public internal(set) var videoCropUnavailable = false
  public var isFloatingVideo: Bool { videoDeparture.isAway }
  public internal(set) var isMiniPlayerDismissed = false
  public internal(set) var isLive = false
  public internal(set) var isLoaded = false
  public internal(set) var requests: [PageRequest] = []
  public internal(set) var reader: ReaderPhase?
  public internal(set) var zoom = PageZoom.standard
  public internal(set) var isDesktopSite = false
  public internal(set) var loginOffer: LoginOffer?
  public internal(set) var saveOffer: SaveOffer?
  public internal(set) var summary: SummaryPhase?
  #if canImport(UIKit)
  public internal(set) var summarySnapshot: UIImage?
  #endif
  public internal(set) var app: PageApp?
  public internal(set) var zap: ElementZapSession?
  public internal(set) var hiddenSelectors: [String] = []
  var hiddenSelectorsHost: String?

  public init(tabID: String, isPrivate: Bool, url: URL? = nil, title: String = "") {
    self.tabID = tabID
    self.isPrivate = isPrivate
    self.url = url
    self.title = title
  }

  public var barHost: String { PageHost.barText(url: failure?.failingURL ?? url, title: title) }

  public var spokenAddress: String {
    PageHost.spoken(host: barHost, incognito: isPrivate, notSecure: shownSecurity.isNotSecure)
  }

  public var request: PageRequest? { isLive ? requests.first : nil }

  public var shareableURL: URL? {
    guard failure == nil, let url, NavigationPolicy.isWebPage(url) else { return nil }
    return url
  }

  public var barTone: PageTone? {
    guard failure == nil else { return nil }
    if isNightShadeActive { return .dark }
    return tone ?? backgroundColor.map { PageTone.of(red: $0.red, green: $0.green, blue: $0.blue) }
  }

  public var isZapping: Bool { zap != nil }
  public var hiddenCount: Int { hiddenSelectors.count }
  public var canHideItems: Bool { failure == nil && hasPainted && shareableURL != nil }

  public var shownSecurity: PageSecurity { failure == nil ? security : .notSecure }

  public var isReadable: Bool { failure == nil && hasPainted && shareableURL != nil }

  func enqueue(_ request: PageRequest) {
    guard requests.count < PageRequestLimits.queued else {
      request.cancel()
      return
    }
    requests.append(request)
  }

  public func finish(_ request: PageRequest, with answer: PageRequestAnswer) {
    request.answer(answer)
    requests.removeAll { $0.id == request.id || $0.isAnswered }
  }

  func cancelRequests() {
    let pending = requests
    requests.removeAll()
    for request in pending { request.cancel() }
  }
}
