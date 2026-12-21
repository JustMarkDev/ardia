import ArdiaCoreKit
import ArdiaDesign
import ArdiaShell
import ArdiaSystem
import ArdiaWeb
import Foundation
import Observation
import UIKit
import WebKit

@Observable
public final class LivePageMenuSource: PageMenuSource {
  @ObservationIgnored private weak var model: AppModel?
  @ObservationIgnored private let runtime: CoreRuntime
  @ObservationIgnored private let sync: SyncCoordinator
  @ObservationIgnored private let currentSpace: () -> String?
  @ObservationIgnored private let web: WebSession
  @ObservationIgnored private let sites: SiteStore
  @ObservationIgnored let nightShade: NightShadeController
  @ObservationIgnored private let translation: TranslationPreferences
  @ObservationIgnored private let canAddToHomeScreen: Bool
  @ObservationIgnored private let copyLink: (URL, Bool) -> Void
  private var pinsOnTheirWay: Set<String> = []
  private var readingList = ReadingListMembership()
  @ObservationIgnored private var readingListTask: Task<Void, Never>?

  public init(
    model: AppModel, runtime: CoreRuntime, sync: SyncCoordinator, currentSpace: @escaping () -> String?, web: WebSession = .shared,
    sites: SiteStore, nightShade: NightShadeController, translation: TranslationPreferences, canAddToHomeScreen: Bool = false,
    copyLink: @escaping (URL, Bool) -> Void = { LinkPasteboard.copy($0, isPrivate: $1) }
  ) {
    self.model = model
    self.runtime = runtime
    self.sync = sync
    self.currentSpace = currentSpace
    self.web = web
    self.sites = sites
    self.nightShade = nightShade
    self.translation = translation
    self.canAddToHomeScreen = canAddToHomeScreen
    self.copyLink = copyLink
  }

  private var exemptHosts: [String] {
    access(keyPath: \.exemptHosts)
    return SettingsBridge.hosts(runtime.client?.settings.get(key: .blockingExemptHosts) ?? .unset)
  }

  private var profile: String {
    currentSpace() ?? sync.view?.profiles.first(where: \.isDefault)?.syncId ?? ""
  }

  private func pageSync(url: String) -> PageMenuSync {
    guard sync.isEnabled else { return .notPaired }
    let devices = (sync.view?.devices ?? []).filter { $0.canReceiveTabs && !$0.isCurrent }.map {
      SendDevice(id: $0.id, name: $0.name, kind: $0.kind == .mac ? .mac : .phone)
    }
    return .paired(devices: devices, isPinned: isPinned(url))
  }

  func isPinned(_ url: String) -> Bool {
    let profile = profile
    if pinsOnTheirWay.contains(Self.pinKey(profile: profile, url: url)) { return true }
    guard let view = sync.view else { return false }
    let shown = view.profiles.first { $0.syncId == profile } ?? view.profiles.first(where: \.isDefault)
    return shown.map { PinnedURLs.contains(url, in: $0.pinned) } ?? false
  }

  nonisolated static func pinKey(profile: String, url: String) -> String { profile + "\n" + url }

  private var isDark: Bool {
    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    return (scene?.keyWindow?.traitCollection ?? scene?.traitCollection)?.userInterfaceStyle == .dark
  }

  private func liveSiteTab(_ tab: CoreTab, url: String) -> WebTab? {
    guard let current = web.existingTab(tab.id), current.isPrivate == tab.isPrivate, current.state.failure == nil,
      let host = current.webView?.url?.host(), host == URL(string: url)?.host() else { return nil }
    return current
  }

  public var facts: PageMenuFacts? {
    guard let model, let (tab, info, url, display) = model.pageMenuContext else { return nil }
    let host = display.hostUnicode.isEmpty ? display.host : display.hostUnicode
    let isWeb = url.hasPrefix("https://") || url.hasPrefix("http://")
    let pageURL = info?.url ?? URL(string: tab.url)
    if !tab.isPrivate, let pageURL, let chosen = PageTranslation.chosenLanguage(in: pageURL) { translation.remember(chosen) }
    let language = translation.target
    let blockers = SiteBlockers(host: display.host, trustedHosts: exemptHosts)
    let live = liveSiteTab(tab, url: url)
    let entry = sites.entry(for: display.host, isPrivate: tab.isPrivate)
    var facts = PageMenuFacts(
      url: url,
      title: info?.title ?? tab.title,
      isWebPage: isWeb,
      isPrivate: tab.isPrivate,
      canGoBack: info?.canGoBack ?? false,
      canGoForward: info?.canGoForward ?? false,
      isLoading: info?.isLoading ?? false,
      blockersOn: blockers.enabled,
      summarizeOffered: info?.canSummarize ?? false,
      canPrint: info?.canPrint ?? false,
      canAddToHomeScreen: canAddToHomeScreen,
      translateLanguage: PageTranslation.displayName(of: language),
      translateOffered: isWeb && tab.hasPage,
      translateAsks: PageTranslation.asks(isPrivate: tab.isPrivate, confirmed: translation.confirmed),
      offersPasswords: false,
      sync: tab.isPrivate ? .notOffered : pageSync(url: tab.url),
      site: SiteFacts(
        host: host,
        nightShade: nightShade.isOn(for: display.host, isPrivate: tab.isPrivate, dark: isDark),
        zoomPercent: live?.state.zoom.percent ?? PageZoom(scale: entry.pageZoom).percent,
        desktopSite: live?.state.isDesktopSite ?? entry.desktopSite ?? false,
        permissions: tab.isPrivate ? [] : sites.permissions(for: display.host)
      )
    )
    facts.tabID = tab.id
    facts.canPopOutVideo = isWeb && model.pageCommands?.canPopOutVideo == true
    facts.site.offersBlockers = !blockers.inherited
    facts.hasApp = model.pageCommands?.pageHasApp ?? false
    facts.canHideItems = isWeb && (info?.canHideItems ?? false)
    facts.hiddenItemCount = isWeb ? info?.hiddenItemCount ?? 0 : 0
    facts.readingList = isWeb && !tab.isPrivate ? readingList.offer(for: readingKey(facts.url)) : .notOffered
    return facts
  }

  public func perform(_ action: PageMenuAction) {
    guard let model else { return }
    let commands = model.pageCommands
    switch action {
    case .back: commands?.goBack()
    case .forward: commands?.goForward()
    case .reload: commands?.reload()
    case .stop: commands?.stop()
    case .reader: commands?.toggleReader()
    case .find: commands?.find()
    case .popOutVideo: commands?.popOutVideo()
    case .share: commands?.share()
    case .summarize: commands?.summarize()
    case .print: commands?.print()
    case .setDesktopSite(let on):
      guard let page = model.pageMenuContext else { return }
      if let live = liveSiteTab(page.tab, url: page.url) {
        live.setDesktopSite(on)
      } else {
        sites.update(page.display.host, isPrivate: page.tab.isPrivate) { $0.desktopSite = on ? true : nil }
      }
    case .setZoom(let percent):
      guard let page = model.pageMenuContext, SiteFacts.standardZoomSteps.contains(percent) else { return }
      if let live = liveSiteTab(page.tab, url: page.url) {
        live.zoom(percent == 100 ? .reset : percent > live.state.zoom.percent ? .zoomIn : .zoomOut)
      } else {
        SiteZoomMemory(sites: sites).store(PageZoom(scale: Double(percent) / 100), for: page.display.host, isPrivate: page.tab.isPrivate)
      }
    case .editAddress:
      model.send(.openSearch(SearchSession(anchor: .address, query: model.selectedTab?.url ?? "", incognito: model.selectedTab?.isPrivate ?? false)))
    case .copyLink:
      guard let tab = model.selectedTab, let url = URL(string: tab.url) else { return }
      copyLink(url, tab.isPrivate)
    case .send(let deviceID):
      guard let tab = model.selectedTab, !tab.isPrivate else { return }
      let profile = currentSpace() ?? sync.view?.profiles.first(where: \.isDefault)?.syncId ?? ""
      let sync = sync
      Task { [weak model] in
        let sent = await sync.send(url: tab.url, title: tab.title, to: deviceID, profile: profile)
        guard let model else { return }
        if sent {
          model.toasts.show(Toast(key: "sent", title: String(localized: "Sent"), systemImage: "paperplane", outcome: .success))
        } else {
          model.toasts.show(Toast(key: "send-failed", title: "Ardia couldn’t send this page.", tone: .warning, outcome: .error))
        }
      }
    case .setBlockers(let on):
      guard let page = model.pageMenuContext, !page.tab.isPrivate, !page.display.host.isEmpty, let client = runtime.client else { return }
      guard let hosts = SiteBlockers.setting(on, for: page.display.host, in: exemptHosts) else { return }
      do {
        try withMutation(keyPath: \.exemptHosts) {
          try client.settings.set(key: .blockingExemptHosts, value: SettingsBridge.hostsValue(hosts))
        }
        commands?.reload()
      } catch { return }
    case .fillPassword:
      model.send(.present(.passwordsPicker))
    case .translate:
      translate()
    case .addToHomeScreen:
      guard let tab = model.selectedTab, !tab.isPrivate else { return }
      commands?.share()
    case .togglePin:
      pin()
    case .setNightShade(let on):
      guard let page = model.pageMenuContext, !page.display.host.isEmpty else { return }
      nightShade.setSite(on, host: page.display.host, isPrivate: page.tab.isPrivate)
    case .revoke(let kind):
      guard let page = model.pageMenuContext, !page.tab.isPrivate, !page.display.host.isEmpty else { return }
      sites.revoke(kind, host: page.display.host)
    case .openInApp:
      commands?.openInApp()
    case .hideDistractingItems:
      commands?.startHidingItems()
    case .showHiddenItems:
      commands?.showHiddenItems()
    case .toggleReadingList:
      toggleReadingList()
    case .openInDefaultBrowser:
      let current = commands?.pageInfo?.url ?? model.selectedTab.flatMap { URL(string: $0.url) }
      guard let url = current, let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http" else { return }
      UIApplication.shared.open(url)
    }
  }

  public func refresh() async {
    let edits = readingList.edits
    await readingListTask?.value
    guard let client = await runtime.openedClient(), let items = try? await client.core.readingList().list(unreadOnly: false, limit: Self.readingListLimit)
    else { return }
    readingList.load(Set(items.map(\.url)), ifUnchangedSince: edits)
  }

  nonisolated static let readingListLimit: UInt32 = 5000

  func readingKey(_ url: String) -> String {
    (try? runtime.validateExternalUrl(url, source: .page))?.url ?? url
  }

  private func toggleReadingList() {
    guard let model, let tab = model.selectedTab, !tab.isPrivate, tab.url.hasPrefix("https://") || tab.url.hasPrefix("http://") else { return }
    let info = model.pageCommands?.pageInfo
    let url = info?.url?.absoluteString ?? tab.url
    let title = info?.title ?? tab.title
    guard let edit = readingList.toggle(readingKey(url)) else { return }
    let wasSaved = edit.wasSaved
    let runtime = runtime
    readingListTask = Task { [weak self, weak model, previous = readingListTask] in
      await previous?.value
      let done: Bool
      if let client = await runtime.openedClient() {
        let list = client.core.readingList()
        if wasSaved {
          done = (try? await list.remove(urls: [url])) != nil
        } else {
          done = (try? await list.add(url: url, title: title)) != nil
        }
      } else {
        done = false
      }
      self?.readingList.settle(edit, succeeded: done)
      guard let model else { return }
      if done {
        _ = model.haptics.play(.success)
      } else {
        model.toasts.show(
          Toast(
            key: "reading-list-failed", title: wasSaved ? String(localized: "Couldn’t Remove from Reading List") : String(localized: "Couldn’t Save to Reading List"),
            tone: .warning, outcome: .error))
      }
    }
  }

  private func translate() {
    guard let model, let tab = model.selectedTab else { return }
    let current = model.pageCommands?.pageInfo?.url ?? URL(string: tab.url)
    guard let page = current, let target = PageTranslation.url(translating: page, into: translation.target) else { return }
    if !tab.isPrivate { translation.confirm() }
    let id = tab.id
    guard let webTab = web.existingTab(id) else {
      if let validated = try? runtime.validateExternalUrl(target.absoluteString, source: .page) { model.openPage(validated) }
      return
    }
    webTab.load(target)
  }

  private func pin() {
    guard let model, let tab = model.selectedTab, !tab.isPrivate, tab.url.hasPrefix("https://") || tab.url.hasPrefix("http://") else { return }
    guard sync.isEnabled else {
      model.toasts.show(
        Toast(
          key: "pin-needs-sync", title: String(localized: "Sync With Your Mac to Pin Tabs"), systemImage: "laptopcomputer",
          action: Toast.Action(title: String(localized: "Set Up")) { [weak model] in model?.send(.present(.settings(page: "sync"))) }))
      return
    }
    guard !isPinned(tab.url) else { return }
    let key = Self.pinKey(profile: profile, url: tab.url)
    let space = profile.isEmpty ? nil : profile
    pinsOnTheirWay.insert(key)
    let runtime = runtime
    let url = tab.url
    let title = tab.title
    Task { [weak self, weak model] in
      let pinned: Bool
      if let client = await runtime.openedClient() {
        pinned = (try? await client.bookmarks.add(url: url, title: title, spaceId: space)) != nil
      } else {
        pinned = false
      }
      guard let model else { return }
      if pinned {
        _ = model.haptics.play(.success)
      } else {
        self?.pinsOnTheirWay.remove(key)
        model.toasts.show(Toast(key: "pin-failed", title: String(localized: "Couldn’t Pin to Your Mac"), tone: .warning, outcome: .error))
      }
    }
  }

  public func addBookmark(url: String, title: String) async -> BookmarkSave {
    guard sync.isEnabled else { return .needsSync }
    if isPinned(url) { return .saved }
    let profile = profile
    let key = Self.pinKey(profile: profile, url: url)
    pinsOnTheirWay.insert(key)
    guard let client = await runtime.openedClient(), (try? await client.bookmarks.add(url: url, title: title, spaceId: profile.isEmpty ? nil : profile)) != nil else {
      pinsOnTheirWay.remove(key)
      return .failed
    }
    return .saved
  }
}
