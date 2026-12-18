import Foundation

nonisolated public enum PageZoomChange: Hashable, Sendable {
  case zoomIn
  case zoomOut
  case reset
}

nonisolated public struct PageInfo: Hashable, Sendable {
  public var tabID: String
  public var url: URL?
  public var title: String
  public var host: String
  public var isPrivate: Bool
  public var isNotSecure: Bool
  public var isLoading: Bool
  public var hasFailed: Bool
  public var canGoBack: Bool
  public var canGoForward: Bool
  public var canFind: Bool
  public var shareableURL: URL?
  public var isReaderAvailable: Bool
  public var isReaderShown: Bool
  public var zoomPercent: Int
  public var canZoomIn: Bool
  public var canZoomOut: Bool
  public var isDesktopSite: Bool
  public var canPrint: Bool
  public var canSummarize: Bool
  public var canHideItems: Bool
  public var hiddenItemCount: Int

  public init(
    tabID: String, url: URL?, title: String, host: String, isPrivate: Bool, isNotSecure: Bool, isLoading: Bool, hasFailed: Bool,
    canGoBack: Bool, canGoForward: Bool, canFind: Bool, shareableURL: URL?, isReaderAvailable: Bool, isReaderShown: Bool,
    zoomPercent: Int, canZoomIn: Bool, canZoomOut: Bool, isDesktopSite: Bool, canPrint: Bool, canSummarize: Bool,
    canHideItems: Bool = false, hiddenItemCount: Int = 0
  ) {
    self.tabID = tabID
    self.url = url
    self.title = title
    self.host = host
    self.isPrivate = isPrivate
    self.isNotSecure = isNotSecure
    self.isLoading = isLoading
    self.hasFailed = hasFailed
    self.canGoBack = canGoBack
    self.canGoForward = canGoForward
    self.canFind = canFind
    self.shareableURL = shareableURL
    self.isReaderAvailable = isReaderAvailable
    self.isReaderShown = isReaderShown
    self.zoomPercent = zoomPercent
    self.canZoomIn = canZoomIn
    self.canZoomOut = canZoomOut
    self.isDesktopSite = isDesktopSite
    self.canPrint = canPrint
    self.canSummarize = canSummarize
    self.canHideItems = canHideItems
    self.hiddenItemCount = hiddenItemCount
  }
}

@MainActor public protocol PageCommands: AnyObject {
  var pageInfo: PageInfo? { get }
  var canPopOutVideo: Bool { get }
  func popOutVideo()
  func find()
  func reload()
  func stop()
  func goBack()
  func goForward()
  func share()
  func toggleReader()
  func zoom(_ change: PageZoomChange)
  func setDesktopSite(_ enabled: Bool)
  func print()
  func summarize()
  var pageHasApp: Bool { get }
  func openInApp()
  func shareItems(for url: String) -> [Any]
  func startHidingItems()
  func showHiddenItems()
}

extension PageCommands {
  public func shareItems(for url: String) -> [Any] {
    URL(string: url).map { [$0] } ?? []
  }

  public var canPopOutVideo: Bool { false }
  public func popOutVideo() {}
  public func startHidingItems() {}
  public func showHiddenItems() {}
}
