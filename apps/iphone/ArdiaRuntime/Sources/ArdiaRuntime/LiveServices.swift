import ArdiaCoreKit
import ArdiaDeck
import ArdiaDesign
import ArdiaLibrary
import ArdiaSettings
import ArdiaShell
import ArdiaSystem
import ArdiaWeb
import CoreFoundation
import Foundation
import SwiftUI
import UIKit
import WebKit
import WidgetKit

public final class LiveServices {
  public let runtime: CoreRuntime
  public let paths: CorePaths
  public let sync: SyncCoordinator
  public let vault: LiveLoginVault
  public let settings: LiveSettings
  public let onboarding: LiveOnboardingSettings
  public let deckSource: LiveDeckSource
  public let library: LiveLibrarySource
  public let pageMenu: LivePageMenuSource
  public let sites: SiteStore
  public let nightShade: NightShadeController
  public let notifications: LiveNotifications
  let rules: LiveContentRuleSource
  let clearOnExit: ClearOnLeaving
  public var forgetIndexedTabs: () async -> Bool = { true }
  public private(set) var deck: DeckController?

  private weak var model: AppModel?
  private let web: WebSession
  private let offersDefaultBrowser: Bool
  private var started = false
  private var unlistedIconsWatch: Task<Void, Never>?
  private var widgetWrite: Task<Void, Never>?
  private var widgetSnapshot: SystemSnapshot?
  private var reloadsAllWidgets = false
  private var recentTabsWatch: Task<Void, Never>?
  private var privateBrowsingWatch: Task<Void, Never>?
  private var lookWatch: Task<Void, Never>?
  private var tabsInUseWatch: Task<Void, Never>?

  static weak var current: LiveServices?

  public init(runtime: CoreRuntime, paths: CorePaths, model: AppModel, web: WebSession = .shared, deviceName: String, offersDefaultBrowser: Bool) {
    self.runtime = runtime
    self.paths = paths
    self.model = model
    self.web = web
    self.offersDefaultBrowser = offersDefaultBrowser
    let sync = SyncCoordinator(runtime: runtime, paths: paths, deviceName: deviceName)
    let deckSource = LiveDeckSource(runtime: runtime, model: model, tabsInUse: { [weak web] in web?.tabIDsInUse ?? [] })
    let currentSpace: () -> String? = { [weak deckSource] in deckSource?.snapshot.currentSpaceId }
    let vault = LiveLoginVault(sync: sync, currentSpace: currentSpace)
    self.sync = sync
    self.deckSource = deckSource
    self.vault = vault
    let sites = SiteStore()
    let nightShade = NightShadeController.live(sites: sites, runtime: runtime, web: web, model: model)
    self.sites = sites
    self.nightShade = nightShade
    let settings = LiveSettings(
      runtime: runtime, sync: sync, vault: vault, bundledLists: Self.bundledListIds(),
      offers: SettingsOffers(pinchToSummarize: true, defaultBrowser: offersDefaultBrowser, isDefaultBrowser: DefaultBrowserStatus.standard.lastKnown == true), sites: sites)
    self.settings = settings
    rules = LiveContentRuleSource(
      runtime: runtime, bundledDirectory: Bundle.main.url(forResource: "ContentRules", withExtension: nil),
      lists: { [weak settings] in await settings?.prepareRuleInputs() ?? [] },
      exemptHosts: { [weak settings] in settings?.trustedHosts ?? [] })
    onboarding = LiveOnboardingSettings(runtime: runtime, sync: sync, offersDefaultBrowser: offersDefaultBrowser)
    pageMenu = LivePageMenuSource(
      model: model, runtime: runtime, sync: sync, currentSpace: currentSpace, web: web, sites: sites, nightShade: nightShade,
      translation: TranslationPreferences(runtime: runtime), canAddToHomeScreen: offersDefaultBrowser)
    library = LiveLibrarySource(
      runtime: runtime,
      downloadsDirectory: DownloadCenter.standardDirectory(),
      actions: LibraryActions(
        cancelDownload: { [weak web] id in web?.downloads.cancel(activityID: id) },
        retryDownload: { [weak model] url in
          guard let model, let validated = try? model.core.validateExternalUrl(url.absoluteString, source: .typed) else { return }
          model.openPage(validated)
        },
        retryPrivateDownload: { [weak web, weak model] id in
          guard let model, let downloads = web?.downloads else { return false }
          return LiveLibrarySource.retryPrivateDownload(id, model: model, downloads: downloads)
        },
        bookmarks: { [weak sync, weak deckSource] in
          guard let profiles = sync?.view?.profiles else { return nil }
          let space = deckSource?.snapshot.currentSpaceId
          let profile = profiles.first { $0.syncId == space } ?? profiles.first(where: \.isDefault) ?? profiles.first
          return profile?.bookmarks
        },
        spaces: { [weak sync, weak deckSource] in
          guard let sync else { return SpacesState(sync: .off) }
          return ViewMapping.spaces(view: sync.view, health: sync.health, currentSpace: deckSource?.snapshot.currentSpaceId)
        },
        privateDownloads: { [weak web, weak model] in
          guard let model, let downloads = web?.downloads else { return [] }
          return LiveLibrarySource.privateItems(from: downloads, showingPrivate: model.isShowingPrivate)
        },
        removePrivateDownloads: { [weak web, weak model] ids in
          guard let model, let downloads = web?.downloads else { return [] }
          return LiveLibrarySource.removePrivateDownloads(ids, showingPrivate: model.isShowingPrivate, from: downloads)
        }
      )
    )
    notifications = LiveNotifications(model: model, downloads: web.downloads)
    notifications.stateChanged = { [weak settings] state in settings?.notifications = state }
    settings.notifications = notifications.state
    clearOnExit = ClearOnLeaving(
      runtime: runtime, model: model, web: web, background: SystemBackgroundWork(),
      forgetsStoredBrowsing: { await Self.forgetStoredBrowsing(isCurrent: $0) })
    Self.current = self
  }

  public func makeDeck(app: AppModel) -> DeckController {
    let deck = DeckController(app: app, source: deckSource, thumbnails: web.snapshots.thumbnails)
    self.deck = deck
    return deck
  }

  static func bundledListIds() -> [String] {
    guard let directory = Bundle.main.url(forResource: "ContentRules", withExtension: nil),
      let names = try? FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false))
    else { return [] }
    return names.filter { $0.hasSuffix(".rules") }.sorted().prefix(64).map { String($0.dropLast(6)) }
  }

  public func start() {
    guard !started else { return }
    started = true
    SyncBackground.coordinator = sync
    web.loginVault = vault
    web.hiddenElements = LiveHiddenElements(runtime: runtime)
    web.sites = sites
    web.configureWebView = { [weak nightShade] webView, isPrivate in
      nightShade?.install(in: webView, isPrivate: isPrivate)
    }
    web.prepareNavigation = { [weak nightShade] webView, host, isPrivate in
      nightShade?.prepare(webView, host: host, isPrivate: isPrivate)
    }
    web.opensAppLinks = { [weak settings] in settings?.choice(.appLinks, as: AppLinks.self) == .app }
    web.summarizer = OnDeviceSummarizer(isEnabled: { [weak settings] in
      settings?.bool(.pageSummaries) ?? UserDefaults.standard.bool(forKey: OnDeviceSummarizer.enabledKey)
    })
    web.background = SystemBackgroundWork()
    web.prewarm()
    web.blocker.source = rules
    settings.ruleCount = { [weak rules] id in rules?.ruleCount(for: id) }
    nightShade.watch(web)
    watchPrivateBrowsingEnd()
    watchRecentTabs()
    watchChosenLook()
    watchTabsInUse()
    web.downloads.observer = DownloadRecorder(runtime: runtime, forwardingTo: web.downloads.observer)
    web.downloads.acceptCancels(from: .shared)
    notifications.watch(web.downloads)
    settings.hooks = SettingsHooks(
      refreshBlocking: { [weak web] in
        guard let web else { return }
        Task { await web.blocker.refresh(isPrivate: false) }
      },
      openPage: { [weak model] text in
        guard let model, let validated = try? model.core.validateExternalUrl(text, source: .typed) else { return }
        model.openPage(validated)
      },
      neverSavedCount: { [weak web] in web?.neverSave.origins.count ?? 0 },
      clearNeverSaved: {},
      exportTabs: { [weak model] in
        guard let model else { return }
        Self.share(text: model.tabs.tabs.filter { !$0.isPrivate && $0.hasPage }.map(\.url).joined(separator: "\n"))
      },
      nightShadeChanged: { [weak nightShade] in nightShade?.applyAll() },
      setNotifications: { [weak notifications] kind, on in notifications?.set(kind, on: on) }
    )
    sync.onViewChanged = { [weak self] view in
      self?.writeWidgets(view)
      if self?.model?.shell.surface == .deck { self?.deck?.deck.refresh() }
      self?.watchUnlistedIcons()
    }
    sync.onReceivedTabs = { [weak model, weak notifications] notices in
      model?.refreshTabs()
      notifications?.receivedTabs(notices)
    }
    OutboxObserver.install { [weak model] in model?.ingestOutbox() }
    WidgetRefresh.install()
    Task {
      guard await runtime.openedClient() != nil else { return }
      clearOnExit.coreOpened()
      await settings.start()
      if let model, onboarding.needsOnboarding, !model.shell.isOnboarding {
        model.send(.beginOnboarding)
      }
      await sync.start()
      watchUnlistedIcons()
      SyncBackground.schedule()
    }
  }

  private func watchUnlistedIcons() {
    guard unlistedIconsWatch == nil else { return }
    unlistedIconsWatch = Task { [runtime, sync] in
      for await event in runtime.events() where event == .iconsUnlisted || event == .resync {
        await FaviconLoader.shared.dropUnlisted {
          try? await runtime.client?.history.listedIcons(synced: sync.view?.profiles ?? [], otherPages: []).sites
        }
      }
    }
  }

  private func watchPrivateBrowsingEnd() {
    guard let model else { return }
    let web = web
    let nightShade = nightShade
    let notifications = notifications
    privateBrowsingWatch = Task {
      for await hasPrivate in Observations({ model.tabs.tabs.contains(where: \.isPrivate) }) where !hasPrivate {
        notifications.dismissPrivatePreview()
        web.sync(with: model.tabs)
        nightShade.endPrivateBrowsing()
      }
    }
  }

  private func watchTabsInUse() {
    let web = web
    tabsInUseWatch = Task { [weak self] in
      var known = web.tabIDsInUse
      for await inUse in Observations({ web.tabIDsInUse }) where inUse != known {
        known = inUse
        if self?.model?.shell.surface == .deck { self?.deck?.deck.refresh() }
      }
    }
  }

  private func watchChosenLook() {
    guard let model else { return }
    let settings = settings
    let sync = sync
    let deckSource = deckSource
    let web = web
    ThemeTextures.tile = { themeTextureTile(name: $0).map { Array($0) } }
    lookWatch = Task { [weak self] in
      for await (syncOn, syncDevices, look, mac, theme, dark, pageDark, iconPreview, allLooks) in Observations({
        let syncOn = sync.isEnabled
        let profiles = syncOn ? sync.view?.profiles ?? [] : []
        let syncDevices = syncOn ? (sync.view?.devices ?? []).filter { $0.canReceiveTabs && !$0.isCurrent }.map(\.name) : []
        let space = deckSource.snapshot.currentSpaceId
        let profile = profiles.first { $0.syncId == space } ?? profiles.first(where: \.isDefault) ?? profiles.first
        let macTheme = { (appDark: Bool) in profile?.theme.flatMap { spaceTheme(theme: $0, appDark: appDark) }.map(LiveThemeMaker.saved) }
        let appearance = sync.view?.look?.appearance
        let allLooks = Dictionary(uniqueKeysWithValues: profiles.compactMap { item in
          LiveThemeMaker.macLook(item).map { (item.syncId, $0) }
        })
        return (
          syncOn, syncDevices,
          settings.chosenLook(syncEnabled: syncOn), LiveThemeMaker.macLook(profile), profile?.theme,
          settings.appliedDark(syncEnabled: syncOn, macAppearance: appearance, macTheme: macTheme),
          settings.chosenDark(syncEnabled: syncOn, macAppearance: appearance),
          settings.appIcon.previewName,
          allLooks
        )
      }) {
        settings.macTheme = { appDark in theme.flatMap { spaceTheme(theme: $0, appDark: appDark) }.map(LiveThemeMaker.saved) }
        let deckSyncChanged = deckSource.syncOn != syncOn || deckSource.devices != syncDevices || deckSource.spaceLooks != allLooks
        if deckSource.syncOn != syncOn { deckSource.syncOn = syncOn }
        if deckSource.devices != syncDevices { deckSource.devices = syncDevices }
        if deckSource.spaceLooks != allLooks { deckSource.spaceLooks = allLooks }
        if deckSyncChanged, model.shell.surface == .deck { self?.deck?.deck.refresh() }
        if model.chosenLook != look { model.chosenLook = look }
        if model.macLook != mac { model.macLook = mac }
        if model.preferredDark != dark { model.preferredDark = dark }
        if model.appIconPreviewName != iconPreview { model.appIconPreviewName = iconPreview }
        let system = (UIApplication.shared.connectedScenes.first as? UIWindowScene)?.screen.traitCollection.userInterfaceStyle ?? .unspecified
        web.pageStyle = pageDark.map { $0 ? .dark : .light } ?? (dark == nil ? .unspecified : system)
      }
    }
  }

  public func scenePhaseChanged(_ phase: ScenePhase) {
    switch phase {
    case .active:
      clearOnExit.becameActive()
      model?.ingestOutbox()
      Task { [notifications] in await notifications.refresh() }
      sync.sceneBecameActive()
      refreshDefaultBrowserStatus()
    case .inactive:
      notifications.dismissPrivatePreview()
    case .background:
      notifications.dismissPrivatePreview()
      sync.sceneEnteredBackground()
      SyncBackground.schedule()
      clearOnExit.left()
    default:
      break
    }
  }

  private func refreshDefaultBrowserStatus() {
    guard offersDefaultBrowser else { return }
    var status = DefaultBrowserStatus.standard
    if model?.openedAsDefaultBrowser == true {
      status.record(isDefault: true)
    } else {
      status.refresh(at: .now) { try UIApplication.shared.isDefault(.webBrowser) }
    }
    status.save()
    if let known = status.lastKnown, settings.offers.isDefaultBrowser != known { settings.offers.isDefaultBrowser = known }
  }

  private func writeWidgets(_ view: SyncView?) {
    var snapshot = ViewMapping.widgetSnapshot(view: view, currentSpace: deckSource.snapshot.currentSpaceId)
    snapshot.recentTabs = recentTabs
    write(snapshot, kinds: nil)
  }

  private var recentTabs: [SystemTab] {
    SystemTabCandidate.recentTabs(
      (model?.tabs.tabs ?? []).map { SystemTabCandidate(id: $0.id, title: $0.title, url: $0.url, isPrivate: $0.isPrivate, lastActiveMs: $0.lastActiveMs) })
  }

  private func watchRecentTabs() {
    guard let model else { return }
    recentTabsWatch = Task { [weak self] in
      for await _ in Observations({ model.tabs.tabs }) {
        try? await Task.sleep(for: .seconds(1))
        guard let self, !Task.isCancelled else { return }
        let recent = self.recentTabs
        var snapshot: SystemSnapshot
        if let current = self.widgetSnapshot {
          snapshot = current
        } else {
          let stored = await Self.load()
          snapshot = self.widgetSnapshot ?? stored
        }
        guard snapshot.recentTabs != recent else { continue }
        snapshot.recentTabs = recent
        self.write(snapshot, kinds: ["RecentTabs"])
      }
    }
  }

  public static func forgetStoredBrowsing(isCurrent: () -> Bool = { true }) async -> Bool {
    let services = current
    guard !Task.isCancelled, isCurrent() else { return false }
    let pages = await (services?.web ?? .shared).forgetSession()
    guard !Task.isCancelled, isCurrent() else { return false }
    services?.nightShade.forgetTones()
    let icons = await FaviconLoader.shared.forget()
    await WKWebsiteDataStore.default().removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast)
    guard !Task.isCancelled, isCurrent() else { return false }
    let widgets = await services?.forgetWidgetTabs() ?? true
    guard !Task.isCancelled, isCurrent() else { return false }
    let indexed = await services?.forgetIndexedTabs() ?? true
    return pages && icons && widgets && indexed
  }

  private func forgetWidgetTabs() async -> Bool {
    guard SnapshotStore.shared != nil else { return true }
    widgetWrite?.cancel()
    await widgetWrite?.value
    let stored = await Self.load()
    var snapshot = widgetSnapshot ?? stored
    snapshot.recentTabs = []
    widgetSnapshot = snapshot
    guard await Self.save(snapshot) else { return false }
    reloadsAllWidgets = false
    WidgetCenter.shared.reloadAllTimelines()
    return true
  }

  private func write(_ snapshot: SystemSnapshot, kinds: [String]?) {
    widgetSnapshot = snapshot
    reloadsAllWidgets = reloadsAllWidgets || kinds == nil
    widgetWrite?.cancel()
    widgetWrite = Task {
      let saved = await Self.save(snapshot)
      guard saved, !Task.isCancelled else { return }
      if self.reloadsAllWidgets {
        self.reloadsAllWidgets = false
        WidgetCenter.shared.reloadAllTimelines()
      } else {
        kinds?.forEach { WidgetCenter.shared.reloadTimelines(ofKind: $0) }
      }
    }
  }

  @concurrent
  nonisolated static func load() async -> SystemSnapshot {
    SnapshotStore.shared?.load() ?? .empty
  }

  @concurrent
  nonisolated static func save(_ snapshot: SystemSnapshot) async -> Bool {
    SnapshotStore.shared?.save(snapshot) ?? false
  }

  static func share(text: String) {
    guard !text.isEmpty, let presenter = FolderPicker.topController() else { return }
    let controller = UIActivityViewController(activityItems: [text], applicationActivities: nil)
    controller.popoverPresentationController?.sourceView = presenter.view
    presenter.present(controller, animated: true)
  }
}

enum OutboxObserver {
  private static var installed = false
  static var handler: (() -> Void)?

  static func install(_ handler: @escaping () -> Void) {
    self.handler = handler
    guard !installed else { return }
    installed = true
    CFNotificationCenterAddObserver(
      CFNotificationCenterGetDarwinNotifyCenter(),
      nil,
      { _, _, _, _, _ in
        Task { @MainActor in OutboxObserver.handler?() }
      },
      AppGroup.outboxNotification as CFString,
      nil,
      .deliverImmediately
    )
  }
}
