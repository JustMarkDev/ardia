import ArdiaDesign
import Foundation
import Observation
import SwiftUI

nonisolated public enum SitePermissionKind: String, Hashable, Sendable, CaseIterable, Codable {
  case camera
  case microphone
  case location
}

nonisolated public struct SendDevice: Hashable, Sendable, Identifiable {
  public enum Kind: String, Hashable, Sendable {
    case mac
    case phone
  }

  public var id: String
  public var name: String
  public var kind: Kind

  public init(id: String, name: String, kind: Kind) {
    self.id = id
    self.name = name
    self.kind = kind
  }
}

nonisolated public enum PageMenuSync: Hashable, Sendable {
  case notOffered
  case notPaired
  case paired(devices: [SendDevice], isPinned: Bool)
}

nonisolated public enum PageMenuReadingList: Hashable, Sendable {
  case notOffered
  case offered(isSaved: Bool)
}

nonisolated public struct SiteFacts: Hashable, Sendable {
  public var host: String
  public var offersBlockers = true
  public var offersNightShade = true
  public var nightShade: Bool
  public var zoomPercent: Int
  public var zoomSteps: [Int]
  public var desktopSite: Bool
  public var permissions: [SitePermissionKind]

  public init(host: String, nightShade: Bool = false, zoomPercent: Int = 100, zoomSteps: [Int] = SiteFacts.standardZoomSteps, desktopSite: Bool = false, permissions: [SitePermissionKind] = []) {
    self.host = host
    self.nightShade = nightShade
    self.zoomPercent = zoomPercent
    self.zoomSteps = zoomSteps
    self.desktopSite = desktopSite
    self.permissions = permissions
  }

  public static let standardZoomSteps = [50, 75, 85, 100, 115, 125, 150, 175, 200, 250, 300]
}

extension AppModel {
  public var pageMenuContext: (tab: CoreTab, info: PageInfo?, url: String, display: DisplayUrl)? {
    guard let tab = selectedTab else { return nil }
    let info = pageCommands?.pageInfo
    if let info, info.tabID != tab.id || info.isPrivate != tab.isPrivate { return nil }
    let url = info?.url?.absoluteString ?? tab.url
    return (tab, info, url, core.displayUrl(url))
  }
}

nonisolated public struct PageMenuSite: Hashable, Sendable, Identifiable {
  public let tabID: String?
  public let host: String
  public let isPrivate: Bool

  public var id: String { "\(tabID ?? "")|\(isPrivate)|\(host)" }
}

nonisolated public struct PageMenuFacts: Hashable, Sendable {
  public var tabID: String?
  public var url: String
  public var title: String
  public var isWebPage: Bool
  public var isPrivate: Bool
  public var canGoBack: Bool
  public var canGoForward: Bool
  public var isLoading: Bool
  public var blockersOn: Bool
  public var blockedCount: Int
  public var summarizeOffered: Bool
  public var canPrint: Bool
  public var shareOffersPrint: Bool
  public var canAddToHomeScreen: Bool
  public var translateLanguage: String?
  public var translateOffered: Bool
  public var translateAsks: Bool
  public var offersPasswords: Bool
  public var offersDefaultBrowser: Bool
  public var sync: PageMenuSync
  public var site: SiteFacts
  public var hasApp = false
  public var canPopOutVideo = false
  public var canHideItems = false
  public var hiddenItemCount = 0
  public var readingList: PageMenuReadingList = .notOffered

  public var currentSite: PageMenuSite? {
    guard isWebPage, !SiteStore.normalize(site.host).isEmpty else { return nil }
    return PageMenuSite(tabID: tabID, host: site.host, isPrivate: isPrivate)
  }

  public init(
    url: String,
    title: String,
    isWebPage: Bool,
    isPrivate: Bool = false,
    canGoBack: Bool = false,
    canGoForward: Bool = false,
    isLoading: Bool = false,
    blockersOn: Bool = true,
    blockedCount: Int = 0,
    summarizeOffered: Bool = false,
    canPrint: Bool = false,
    shareOffersPrint: Bool = true,
    canAddToHomeScreen: Bool = false,
    translateLanguage: String? = nil,
    translateOffered: Bool = false,
    translateAsks: Bool = true,
    offersPasswords: Bool = false,
    offersDefaultBrowser: Bool = false,
    sync: PageMenuSync = .notOffered,
    site: SiteFacts
  ) {
    self.url = url
    self.title = title
    self.isWebPage = isWebPage
    self.isPrivate = isPrivate
    self.canGoBack = canGoBack
    self.canGoForward = canGoForward
    self.isLoading = isLoading
    self.blockersOn = blockersOn
    self.blockedCount = blockedCount
    self.summarizeOffered = summarizeOffered
    self.canPrint = canPrint
    self.shareOffersPrint = shareOffersPrint
    self.canAddToHomeScreen = canAddToHomeScreen
    self.translateLanguage = translateLanguage
    self.translateOffered = translateOffered
    self.translateAsks = translateAsks
    self.offersPasswords = offersPasswords
    self.offersDefaultBrowser = offersDefaultBrowser
    self.sync = sync
    self.site = site
  }
}

nonisolated public enum PageMenuAction: Hashable, Sendable {
  case back
  case forward
  case reload
  case stop
  case editAddress
  case reader
  case find
  case copyLink
  case share
  case popOutVideo
  case summarize
  case send(deviceID: String)
  case setBlockers(Bool)
  case fillPassword
  case translate
  case print
  case addToHomeScreen
  case openInDefaultBrowser
  case openInApp
  case togglePin
  case setNightShade(Bool)
  case setZoom(percent: Int)
  case setDesktopSite(Bool)
  case revoke(SitePermissionKind)
  case hideDistractingItems
  case showHiddenItems
  case toggleReadingList
}

public protocol PageMenuSource: AnyObject, Observable {
  var facts: PageMenuFacts? { get }
  func perform(_ action: PageMenuAction)
  func refresh() async
}

extension PageMenuSource {
  public func refresh() async {}

  public func perform(_ action: PageMenuAction, for site: PageMenuSite) {
    guard facts?.currentSite == site else { return }
    switch action {
    case .setNightShade, .setZoom, .setDesktopSite, .translate: perform(action)
    case .setBlockers, .revoke:
      if !site.isPrivate { perform(action) }
    default: break
    }
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var pageMenuSource: (any PageMenuSource)?
}
