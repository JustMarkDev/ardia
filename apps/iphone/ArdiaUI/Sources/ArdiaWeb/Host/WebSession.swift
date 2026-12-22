#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import ArdiaShell
import AVFAudio
import AVKit
import Foundation
import Observation
import UIKit
import WebKit

@Observable
public final class WebSession {
  public static let applicationName = "Version/26.0 Mobile/15E148 Safari/604.1"
  public static let shared = WebSession()
  public static let loadedLimit = 6

  public let snapshots: TabSnapshotStore
  public let downloads: DownloadCenter
  public private(set) var liveTabID: String?
  public private(set) var revision = 0
  public private(set) var mediaRevision = 0
  public internal(set) var peek: PagePeek?

  @ObservationIgnored public let blocker: ContentBlocker
  @ObservationIgnored let sessions: SessionStateStore
  @ObservationIgnored public private(set) var certificateExceptions = CertificateExceptions()
  @ObservationIgnored public var haptics: Haptics?
  @ObservationIgnored public var isInspectable = false
  #if DEBUG
  @ObservationIgnored public var tracePageFrames = false
  @ObservationIgnored public var skipDataDetection = false
  #endif
  @ObservationIgnored weak var model: AppModel?
  @ObservationIgnored private var liveOwnerID: UUID?
  @ObservationIgnored private var tabs: [String: WebTab] = [:]
  @ObservationIgnored private var privateStore: WKWebsiteDataStore?
  @ObservationIgnored private var nowPlaying: NowPlayingBridge?
  @ObservationIgnored public var loginVault: any LoginVault = UnconnectedLoginVault()
  @ObservationIgnored public var hiddenElements: any HiddenElementStore = UnconnectedHiddenElementStore()
  @ObservationIgnored public var summarizer: (any PageSummarizing)?
  @ObservationIgnored public var sites: SiteStore?
  @ObservationIgnored public var configureWebView: ((WKWebView, Bool) -> Void)?
  @ObservationIgnored public var prepareNavigation: ((WKWebView, String?, Bool) -> Void)?
  @ObservationIgnored public var opensAppLinks: () -> Bool = { false }
  @ObservationIgnored public internal(set) var neverSave = NeverSaveList()
  @ObservationIgnored private var pendingSaves: [UUID: PendingSave] = [:]
  @ObservationIgnored public var background: any BackgroundWork = ImmediateBackgroundWork()
  @ObservationIgnored private var keptTabIDs: Set<String>?
  @ObservationIgnored private var warmView: WKWebView?
  @ObservationIgnored private lazy var preferences: WKPreferences = {
    let preferences = WKPreferences()
    preferences.isFraudulentWebsiteWarningEnabled = true
    preferences.javaScriptCanOpenWindowsAutomatically = false
    preferences.isElementFullscreenEnabled = true
    return preferences
  }()
  @ObservationIgnored public var pageStyle: UIUserInterfaceStyle = .unspecified {
    didSet { tabs.values.forEach { $0.webView?.overrideUserInterfaceStyle = pageStyle } }
  }
  @ObservationIgnored private var warming: Task<Void, Never>?
  @ObservationIgnored public var mediaPreferences = MediaPreferences() {
    didSet {
      if oldValue.keepsPlaying && !mediaPreferences.keepsPlaying { cancelVideoDeparture() }
      if mediaPreferences != oldValue { nowPlaying?.update() }
    }
  }
  @ObservationIgnored private var departingVideos: [() -> Void] = []
  @ObservationIgnored private var pictureInPictureReturn = PictureInPictureReturn()
  @ObservationIgnored private var appObservers: [any NSObjectProtocol] = []
  @ObservationIgnored private var mediaDeparture = MediaDeparture()
  @ObservationIgnored private var floatGrace: Task<Void, Never>?
  #if canImport(ActivityKit)
  @ObservationIgnored private let liveActivities = DownloadLiveActivities()
  #endif

  public init(
    snapshots: TabSnapshotStore = TabSnapshotStore(),
    downloads: DownloadCenter = DownloadCenter(),
    sessions: SessionStateStore = .standard(),
    blocker: ContentBlocker = ContentBlocker()
  ) {
    self.snapshots = snapshots
    self.downloads = downloads
    self.sessions = sessions
    self.blocker = blocker
    downloads.onFailure = { [weak self] name, reason in
      self?.model?.toasts.show(.downloadFailed(file: name, detail: reason.detail))
    }
    #if canImport(ActivityKit)
    downloads.observer = liveActivities
    #endif
    let center = NotificationCenter.default
    appObservers = [
      center.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.appWillResignActive() }
      },
      center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.appDidBecomeActive() }
      },
      center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.appDidEnterBackground() }
      },
      center.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] note in
        guard (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt) == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue else { return }
        MainActor.assumeIsolated { self?.cancelVideoDeparture() }
      },
    ]
    if #available(iOS 27, *) {
      appObservers.append(center.addObserver(forName: AVAudioSession.didBecomeInactiveNotification, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.cancelVideoDeparture() }
      })
    } else {
      appObservers.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
        guard (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt) == AVAudioSession.InterruptionType.began.rawValue else { return }
        MainActor.assumeIsolated { self?.cancelVideoDeparture() }
      })
    }
  }

  public func attach(_ model: AppModel) {
    guard self.model !== model else { return }
    self.model = model
    haptics = model.haptics
    model.selectedTabLoader = { [weak self, weak model] validated in
      guard let self, let model, let selected = model.selectedTab, let url = NavigationPolicy.pageLink(validated.url) else { return false }
      self.tab(for: selected).load(url)
      return true
    }
    model.pageCommands = self
    #if canImport(FoundationModels)
    if summarizer == nil { summarizer = OnDeviceSummarizer() }
    #endif
    if blocker.source is NoContentRules {
      let bundled = Bundle.main.url(forResource: "ContentRules", withExtension: nil)
      blocker.source = CoreContentRuleSource(core: model.core, bundledDirectory: bundled) { Self.bundledLists(in: bundled) }
    }
    Task { await blocker.refresh(isPrivate: false) }
  }

  public func tab(for core: CoreTab) -> WebTab {
    if let existing = tabs[core.id] { return existing }
    let url = NavigationPolicy.pageLink(core.url)
    let tab = WebTab(id: core.id, isPrivate: core.isPrivate, url: url, title: core.title, session: self)
    tabs[core.id] = tab
    return tab
  }

  public func existingTab(_ id: String) -> WebTab? { tabs[id] }

  func adoptPeek(_ tab: WebTab, as id: String) {
    tab.becomeTab(id: id)
    tabs[id] = tab
    if tab.state.media != nil || tab.isCapturing { mediaChanged(tab) }
  }

  fileprivate func tabs(_ id: String) -> WebTab? { tabs[id] }

  public var liveTab: WebTab? { liveTabID.flatMap { tabs[$0] } }

  @discardableResult
  public func show(_ core: CoreTab, owner: UUID? = nil) -> WebTab {
    if let peek, peek.sourceID != core.id { closePeek() }
    let next = tab(for: core)
    if liveTabID != core.id {
      liveTab?.park()
      liveTabID = core.id
    }
    liveOwnerID = owner
    next.makeLive()
    enforceLoadedLimit()
    prefetchNeighbours(of: core)
    revision &+= 1
    return next
  }

  private func prefetchNeighbours(of core: CoreTab) {
    guard let tabs = model?.tabs.tabs.filter({ $0.isPrivate == core.isPrivate }), let index = tabs.firstIndex(where: { $0.id == core.id }) else { return }
    let neighbours = [index - 1, index + 1].filter(tabs.indices.contains).map { tabs[$0].id }
    snapshots.prefetch(neighbours)
  }

  public func parkLive(owner: UUID? = nil) {
    guard liveOwnerID == owner else { return }
    liveTab?.park()
    liveOwnerID = nil
  }

  public func sync(with snapshot: CoreTabsSnapshot) {
    let alive = Set(snapshot.tabs.map(\.id))
    for (id, tab) in tabs where !alive.contains(id) {
      tab.discard()
      tabs[id] = nil
      snapshots.remove(id)
      sessions.remove(id)
      if liveTabID == id { liveTabID = nil }
    }
    if let peek, !alive.contains(peek.sourceID) { closePeek() }
    if !snapshot.tabs.contains(where: \.isPrivate) { endPrivateSession() }
    guard snapshot.revision > 0 else { return }
    let kept = Set(snapshot.tabs.filter { !$0.isPrivate }.map(\.id))
    guard kept != keptTabIDs else { return }
    keptTabIDs = kept
    sessions.prune(keeping: kept)
    snapshots.pruneDisk(keeping: kept)
  }

  public var isFloatingVideo: Bool {
    mediaTabs.contains { $0.state.media?.inPictureInPicture == true }
  }

  public var mayFloatVideo: Bool {
    isFloatingVideo || mediaTabs.contains { $0.state.media?.isVideo == true && $0.state.media?.state == .playing }
  }

  public func closeAllPages() {
    closePeek()
    for tab in tabs.values { tab.discard() }
    tabs.removeAll()
    liveTabID = nil
    liveOwnerID = nil
    keptTabIDs = nil
    certificateExceptions = CertificateExceptions()
    pendingSaves.removeAll()
    endPrivateSession()
    mediaRevision &+= 1
    nowPlaying?.update()
    revision &+= 1
  }

  public func forgetSession() async -> Bool {
    closeAllPages()
    let pages = await sessions.removeAll()
    let pictures = await snapshots.removeAll()
    return pages && pictures
  }

  public func didReceiveMemoryWarning() {
    let kept = tabIDsInUse
    for tab in tabs.values where tab.id != liveTabID && !kept.contains(tab.id) && tab.webView != nil {
      tab.unload()
    }
    warming?.cancel()
    warmView = nil
    snapshots.trimMemory(keeping: Set([liveTabID].compactMap(\.self)))
  }

  private func appWillResignActive() {
    pictureInPictureReturn.resignedActive()
    cancelVideoDeparture()
    guard mediaPreferences.keepsPlaying else { return }
    if mediaTabs.contains(where: { $0.state.media?.state == .playing }) {
      if nowPlaying == nil { nowPlaying = NowPlayingBridge(session: self) }
      nowPlaying?.configureAudioSessionIfNeeded()
      nowPlaying?.update()
    }
    let deadline = (Date().timeIntervalSince1970 + 1.5) * 1000
    departingVideos = mediaTabs.compactMap { $0.prepareVideoDeparture(deadline: deadline) }
  }

  private func cancelVideoDeparture() {
    for cancel in departingVideos { cancel() }
    departingVideos.removeAll()
  }

  private func appDidEnterBackground() {
    floatGrace?.cancel()
    let supported = AVPictureInPictureController.isPictureInPictureSupported()
    guard let leaving = mediaDeparture.left(keepsPlaying: mediaPreferences.keepsPlaying, pictureInPictureSupported: supported) else { return }
    sendToMedia(leaving.now)
    guard let departed = leaving.checkAfterGrace else { return }
    floatGrace = Task { [weak self] in
      try? await Task.sleep(for: MediaDeparture.floatGrace)
      guard !Task.isCancelled, let self, let command = self.mediaDeparture.afterGrace(departed, keepsPlaying: self.mediaPreferences.keepsPlaying) else { return }
      self.sendToMedia(command)
    }
  }

  private var mediaTabs: [WebTab] {
    (Array(tabs.values) + [peek?.tab].compactMap(\.self)).filter { $0.state.media != nil }
  }

  private func sendToMedia(_ command: MediaCommand) {
    for tab in mediaTabs { tab.send(command) }
  }

  private func appDidBecomeActive() {
    cancelVideoDeparture()
    mediaDeparture.returned()
    floatGrace?.cancel()
    floatGrace = nil
    guard let id = pictureInPictureReturn.becameActive(at: ProcessInfo.processInfo.systemUptime) else { return }
    returnToTab(id)
  }

  func pictureInPictureEnded(_ tab: WebTab, stillPlaying: Bool) {
    guard let id = pictureInPictureReturn.ended(tab.id, stillPlaying: stillPlaying, at: ProcessInfo.processInfo.systemUptime) else { return }
    returnToTab(id)
  }

  private func returnToTab(_ id: String) {
    guard let model, let tab = tabs[id],
      tab.isPrivate == (model.shell.surface == .browsing ? model.selectedTab?.isPrivate ?? false : model.isIncognito),
      let core = model.tabs.tabs.first(where: { $0.id == id }), model.miniPlayerEverySpace || model.spaceScope.contains(core)
    else { return }
    model.returnFromPictureInPicture(to: id)
  }

  public func sceneDidEnterBackground() {
    for tab in tabs.values { tab.saveState() }
    liveTab?.captureSnapshot()
    let sessions = sessions
    background.run(named: "ardia.web.sessions") { await sessions.flushed() }
  }

  public func prewarm(after delay: Duration = .milliseconds(800)) {
    guard warming == nil, warmView == nil else { return }
    warming = Task { [weak self] in
      try? await Task.sleep(for: delay)
      guard let self, !Task.isCancelled else { return }
      self.warming = nil
      guard self.warmView == nil, !self.tabs.values.contains(where: { $0.webView != nil }) else { return }
      self.warmView = WKWebView(frame: .zero, configuration: self.configuration(isPrivate: false))
    }
  }

  func takeWarmView(isPrivate: Bool) -> WKWebView? {
    warming?.cancel()
    warming = nil
    guard !isPrivate, let view = warmView else { return nil }
    warmView = nil
    return view
  }

  public func setInsets(top: CGFloat, bottom: CGFloat) {
    liveTab?.setInsets(top: top, bottom: bottom)
  }

  func configuration(isPrivate: Bool) -> WKWebViewConfiguration {
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = isPrivate ? privateDataStore() : .default()
    configuration.userContentController = WKUserContentController()
    configuration.applicationNameForUserAgent = Self.applicationName
    configuration.defaultWebpagePreferences.preferredContentMode = .mobile
    configuration.defaultWebpagePreferences.allowsContentJavaScript = true
    configuration.allowsInlineMediaPlayback = true
    configuration.allowsPictureInPictureMediaPlayback = true
    configuration.allowsAirPlayForMediaPlayback = true
    configuration.mediaTypesRequiringUserActionForPlayback = .audio
    configuration.upgradeKnownHostsToHTTPS = true
    configuration.preferences = preferences
    configuration.dataDetectorTypes = [.phoneNumber, .address, .calendarEvent, .trackingNumber, .flightNumber]
    #if DEBUG
    if skipDataDetection { configuration.dataDetectorTypes = [] }
    #endif
    return configuration
  }

  private func privateDataStore() -> WKWebsiteDataStore {
    if let privateStore { return privateStore }
    let store = WKWebsiteDataStore.nonPersistent()
    privateStore = store
    return store
  }

  private func endPrivateSession() {
    sites?.endPrivateBrowsing()
    guard privateStore != nil else { return }
    privateStore = nil
    certificateExceptions.forgetPrivate()
    snapshots.forgetPrivate()
    downloads.forgetPrivate()
  }

  public var tabIDsInUse: Set<String> {
    _ = mediaRevision
    return Set(tabs.values.filter {
      $0.state.isFloatingVideo || $0.state.media?.state == .playing || $0.state.media?.inPictureInPicture == true || $0.isCapturing
    }.map(\.id))
  }

  private func enforceLoadedLimit() {
    let kept = tabIDsInUse.union([liveTabID].compactMap(\.self))
    let loaded = tabs.values.filter { $0.webView != nil && !kept.contains($0.id) }.sorted { $0.lastShown < $1.lastShown }
    let excess = loaded.count - (Self.loadedLimit - kept.count)
    guard excess > 0 else { return }
    for tab in loaded.prefix(excess) { tab.unload() }
  }

  func allowCertificate(_ site: UntrustedSite, isPrivate: Bool) {
    certificateExceptions.allow(site, isPrivate: isPrivate)
    for tab in tabs.values where tab.isPrivate == isPrivate { tab.refreshPendingSecurity() }
    if let peek, peek.isPrivate == isPrivate { peek.tab.refreshPendingSecurity() }
  }

  func pageMoved(_ tab: WebTab) {
    if tab.id == liveTabID { revision &+= 1 }
  }

  func pageCommitted(_ tab: WebTab) {
    if tab.id == liveTabID { revision &+= 1 }
  }

  func mediaChanged(_ tab: WebTab) {
    mediaRevision &+= 1
    if nowPlaying == nil, tab.state.media != nil, !tab.isPrivate { nowPlaying = NowPlayingBridge(session: self) }
    nowPlaying?.update()
  }

  func mediaSeeked(_ tab: WebTab) {
    nowPlaying?.update()
  }

  public var mediaTab: WebTab? {
    _ = mediaRevision
    let shown = tabs.values.filter { $0.state.media != nil && !$0.state.isMiniPlayerDismissed }
    return shown.filter { !$0.isPrivate && $0.state.media?.state == .playing }.max { $0.lastShown < $1.lastShown }
      ?? shown.max { $0.lastShown < $1.lastShown }
  }

  public func mediaTab(isPrivate: Bool, where admits: (WebTab) -> Bool = { _ in true }) -> WebTab? {
    _ = mediaRevision
    let shown = tabs.values.filter { $0.isPrivate == isPrivate && $0.state.media != nil && !$0.state.isMiniPlayerDismissed && admits($0) }
    return shown.filter { $0.state.media?.state == .playing }.max { $0.lastShown < $1.lastShown }
      ?? shown.max { $0.lastShown < $1.lastShown }
  }

  var playingTab: WebTab? {
    tabs.values.filter { !$0.isPrivate && $0.state.media?.state == .playing }.max { $0.lastShown < $1.lastShown }
  }

  func openInNewTab(_ url: URL, from tab: WebTab, background: Bool) {
    guard let model, NavigationPolicy.isWebPage(url) else { return }
    do {
      let validated = try model.core.validateExternalUrl(url.absoluteString, source: .page)
      let previous = model.selectedTab?.id
      model.openPage(validated, isPrivate: tab.isPrivate)
      if background, let previous { model.selectTab(id: previous) }
    } catch {
      model.toasts.show(.noAppCanOpen())
    }
  }

  func closeRequested(_ tab: WebTab) {
    if tab.isPeek {
      if peek?.tab === tab { closePeek() }
      return
    }
    model?.closeTab(id: tab.id)
  }

  func openExternal(_ url: URL) {
    UIApplication.shared.open(url, options: [:]) { [weak self] opened in
      if !opened { self?.model?.toasts.show(.noAppCanOpen()) }
    }
  }

  func copyLink(_ url: URL, isPrivate: Bool) {
    LinkPasteboard.copy(url, isPrivate: isPrivate)
    model?.toasts.show(.copiedLink())
  }

  func share(_ url: URL) {
    model?.send(.present(.share(url: url.absoluteString)))
  }
}

struct PendingSave {
  let origin: LoginOrigin
  let username: String
  let password: String
  let heldAt: TimeInterval
}


extension WebSession {
  nonisolated static func bundledLists(in directory: URL?) -> [CoreFilterList] {
    guard let directory, let names = try? FileManager.default.contentsOfDirectory(atPath: directory.path(percentEncoded: false)) else { return [] }
    return names.filter { $0.hasSuffix(".rules") }.sorted().prefix(64).map { CoreFilterList(id: String($0.dropLast(6)), source: .bundled) }
  }

  func commitNavigation(_ tab: WebTab, navigationId: UInt64, transition: CoreTransition) {
    guard !tab.isPeek, let model, let navigation = model.core.navigation, let url = tab.state.url, NavigationPolicy.isWebPage(url) else { return }
    let commit = CoreNavigationCommit(
      tabId: tab.id,
      navigationId: navigationId,
      url: url.absoluteString,
      title: tab.state.title,
      faviconUrl: nil,
      transition: transition,
      canGoBack: tab.state.canGoBack,
      canGoForward: tab.state.canGoForward,
      committedMs: Int64(Date().timeIntervalSince1970 * 1000)
    )
    Task { _ = try? await navigation.commitNavigation(commit) }
  }

  func holdPendingSave(_ offer: SaveOffer, password: String) {
    let now = ProcessInfo.processInfo.systemUptime
    pendingSaves = pendingSaves.filter { now - $0.value.heldAt < LoginArming.keptFor }
    pendingSaves[offer.id] = PendingSave(origin: offer.origin, username: offer.username, password: password, heldAt: now)
  }

  func commitPendingSave(_ offer: SaveOffer) {
    guard let pending = pendingSaves.removeValue(forKey: offer.id),
      ProcessInfo.processInfo.systemUptime - pending.heldAt < LoginArming.keptFor
    else { return }
    let vault = loginVault
    Task { [weak self] in
      switch await vault.save(origin: pending.origin, username: pending.username, password: pending.password) {
      case .saved: self?.haptics?.play(.success)
      case .cancelled: break
      case .failed: self?.model?.toasts.show(Toast(key: "password-save-failed", title: "Ardia couldn’t save this password.", tone: .warning, outcome: .error))
      }
    }
  }

  func declinePendingSave(_ offer: SaveOffer) {
    pendingSaves[offer.id] = nil
    if !offer.isUpdate { neverSave.add(offer.origin) }
  }
}

extension WebSession: PageCommands {
  private var selected: WebTab? {
    guard let id = model?.selectedTab?.id else { return liveTab }
    return tabs(id)
  }

  public var pageInfo: PageInfo? { selected?.pageInfo }

  private var popOutTab: WebTab? {
    guard let model, model.shell.surface == .browsing, let core = model.selectedTab, model.spaceScope.contains(core),
      let tab = liveTab, tab.id == core.id, tab.isPrivate == core.isPrivate, tab.state.isLive,
      tab.state.failure == nil, !tab.state.isFloatingVideo, tab.state.media?.canPopOut == true,
      AVPictureInPictureController.isPictureInPictureSupported() else { return nil }
    return tab
  }

  public var canPopOutVideo: Bool { popOutTab != nil }
  public func popOutVideo() { popOutTab?.send(.enterPictureInPicture) }
  public func find() { selected?.presentFind() }
  public func reload() { selected?.reload() }
  public func stop() { selected?.stopLoading() }
  public func goBack() { selected?.goBack() }
  public func goForward() { selected?.goForward() }

  public func share() {
    guard let url = selected?.state.shareableURL else { return }
    share(url)
  }

  public func toggleReader() {
    guard let tab = selected, let model else { return }
    if tab.state.reader == nil, tab.state.isReadable {
      tab.showReader()
      model.present(.reader, from: .reader)
    } else if model.shell.cover == .reader {
      model.send(.dismissCover)
    }
  }

  public func zoom(_ change: PageZoomChange) { selected?.zoom(change) }
  public func setDesktopSite(_ enabled: Bool) { selected?.setDesktopSite(enabled) }
  public func print() { selected?.printPage() }
  public func summarize() { selected?.summarize() }

  public func captureLiveSnapshot(for tabID: String) {
    existingTab(tabID)?.captureLiveSnapshot()
  }
  public var pageHasApp: Bool { selected?.pageApp != nil }
  public func openInApp() { selected?.openInApp() }
  public func startHidingItems() { selected?.startElementZap() }
  public func showHiddenItems() { selected?.showHiddenItems() }
}
#endif
