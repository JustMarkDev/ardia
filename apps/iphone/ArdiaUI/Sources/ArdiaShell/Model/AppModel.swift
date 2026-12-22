import ArdiaDesign
import Foundation
import Observation
import SwiftUI

@Observable
public final class AppModel {
  public let core: any CoreServices
  public let haptics: Haptics
  public let toasts: ToastCenter

  public private(set) var shell: ShellState
  public private(set) var tabs: CoreTabsSnapshot
  public private(set) var scenePhase: ScenePhase = .inactive
  public private(set) var memoryWarnings = 0
  public private(set) var pageReveals = 0
  public private(set) var openedAsDefaultBrowser = false
  public private(set) var heldLink: ReceivedLink?
  public private(set) var lastRefusal: LinkRefusal?
  public var searchAnchors: [SearchAnchorID: ResolvedSearchAnchor] = [:]
  public var toastAnchor: ToastAnchor = .none
  public var isMiniPlayerShowing = false
  public var miniPlayerDock = MiniPlayerDock.resting
  public var miniPlayerEverySpace = false
  public var spaceScope = SpaceScope.unsplit
  public var swipesByUse = false
  public var syncedLook: SpaceLook = .defaultLook
  public var chosenLook: SpaceLook?
  public var macLook: SpaceLook?
  public var preferredDark: Bool?
  public var appIconPreviewName = "AppIconPreview-default"
  public var spaceLook: SpaceLook { chosenLook ?? macLook ?? syncedLook }
  public var isIncognito = false
  public private(set) var isSearchClosing = false
  public private(set) var searchEpoch = 0
  public var onboardingStep: Int?
  public private(set) var outboxWaiting: UInt32 = 0
  public private(set) var presentationOrigin: PresentationOrigin?
  public private(set) var awaitingHydration: Bool

  @ObservationIgnored private let intake: LinkIntake
  @ObservationIgnored private let background: any BackgroundWork
  @ObservationIgnored private let now: () -> ContinuousClock.Instant
  @ObservationIgnored private let wallClockMs: () -> Int64
  @ObservationIgnored private var recentOpens = RecentOpens()
  @ObservationIgnored var pinnedTabs = PinnedTabs()
  @ObservationIgnored private var hydrationPending = true
  @ObservationIgnored private var launchLinks: [ReceivedLink] = []
  @ObservationIgnored private var linkEpoch = 0
  @ObservationIgnored private var restoredSurface: Surface?
  @ObservationIgnored public var selectedTabLoader: ((ValidatedUrl) -> Bool)?
  @ObservationIgnored public var pageCommands: (any PageCommands)?
  @ObservationIgnored public var refreshSpaceScope: () -> Void = {}
  @ObservationIgnored public var isSyncEnabled: () -> Bool = { false }
  @ObservationIgnored public var makeSettingsSearch: () -> (any SettingsSearching)? = { nil }
  @ObservationIgnored public var canSearchByVoice: () -> Bool = { true }
  @ObservationIgnored public var restoreArchivedTab: (String) -> Bool = { _ in false }
  @ObservationIgnored public var airTraffic: AirTrafficStore?
  @ObservationIgnored public var moveTabToSpace: (_ tabID: String, _ spaceID: String) -> Bool = { _, _ in false }

  public init(
    core: any CoreServices,
    haptics: Haptics = Haptics(),
    signer: any LinkSigning = UnsignedLinks(),
    background: any BackgroundWork = ImmediateBackgroundWork(),
    now: @escaping () -> ContinuousClock.Instant = { .now },
    wallClockMs: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) },
    toastClock: any Clock<Duration> = ContinuousClock()
  ) {
    self.core = core
    self.haptics = haptics
    self.background = background
    self.now = now
    self.wallClockMs = wallClockMs
    toasts = ToastCenter(haptics: haptics, clock: toastClock)
    intake = LinkIntake(core: core, signer: signer)
    let opening = core.isOpening
    let snapshot = core.tabsSnapshot()
    tabs = snapshot
    shell = ShellState(surface: snapshot.selected?.hasPage == true ? .browsing : .start)
    awaitingHydration = opening
  }

  public static let linkDeadline: Duration = .seconds(8)
  public static let hydrationWait: Duration = .milliseconds(250)

  public var holdsStartForHydration: Bool {
    awaitingHydration && shell.surface == .start && shell.search == nil && shell.sheet == nil && shell.cover == nil && !shell.isOnboarding
  }

  public func stopAwaitingHydration() {
    if awaitingHydration { awaitingHydration = false }
  }

  public static func preview(surface: Surface = .start) -> AppModel {
    let model = AppModel(core: PreviewCoreServices.demo())
    if surface == .deck { model.send(.openDeck) }
    if surface == .browsing, let first = model.tabs.tabs.first { model.selectTab(id: first.id) }
    return model
  }

  public var selectedTab: CoreTab? { tabs.selected }

  public func present(_ route: SheetRoute, from source: PresentationSourceID) {
    presentationOrigin = PresentationOrigin(presentation: .sheet(route), source: source)
    send(.present(route))
  }

  public func present(_ route: CoverRoute, from source: PresentationSourceID) {
    presentationOrigin = PresentationOrigin(presentation: .cover(route), source: source)
    send(.presentCover(route))
  }

  public func presentationSource(for presentation: ShellState.Presentation) -> PresentationSourceID? {
    presentationOrigin?.presentation == presentation ? presentationOrigin?.source : nil
  }

  public func revealSelectedPage() {
    pageReveals += 1
  }

  public func beginSearchClose() -> Int {
    isSearchClosing = true
    return searchEpoch
  }

  public func finishSearchClose(_ epoch: Int) {
    guard isSearchClosing, epoch == searchEpoch else { return }
    send(.closeSearch)
  }

  public func send(_ event: ShellEvent) {
    let wasOnboarding = shell.isOnboarding
    var next = shell
    next.handle(event)
    if next != shell { shell = next }
    if isSearchClosing, shell.search == nil || event.opensSearch {
      isSearchClosing = false
      searchEpoch += 1
    }
    if event.endsPresentation, let origin = presentationOrigin, !origin.isShowing(in: shell) { presentationOrigin = nil }
    if wasOnboarding, !shell.isOnboarding, let held = heldLink {
      heldLink = nil
      launchLinks.removeAll()
      dispatch(held)
    }
  }

  @discardableResult
  public func selectTab(id: String?) -> Bool {
    do {
      tabs = try core.apply(.select(id: id), nowMs: wallClockMs())
      send(.showSelectedTab(hasPage: tabs.selected?.hasPage == true))
      return true
    } catch {
      reportStorage(error)
      return false
    }
  }

  public func closeTab(id: String) {
    do {
      tabs = try core.apply(.close(id: id), nowMs: wallClockMs())
      send(.tabsChanged(selectedHasPage: tabs.selected?.hasPage == true))
    } catch {
      reportStorage(error)
    }
  }

  @discardableResult
  public func openPage(_ url: ValidatedUrl, isPrivate: Bool = false) -> Bool {
    do {
      tabs = try core.apply(.open(url: url.url, isPrivate: isPrivate, fromAnotherApp: url.fromAnotherApp), nowMs: wallClockMs())
      send(.showSelectedTab(hasPage: true))
      return true
    } catch {
      reportStorage(error)
      return false
    }
  }

  public func loadInSelectedTab(_ url: ValidatedUrl, isPrivate: Bool = false) {
    guard let selected = selectedTab, selected.isPrivate == isPrivate, selectedTabLoader?(url) == true else {
      openPage(url, isPrivate: isPrivate)
      return
    }
    send(.showSelectedTab(hasPage: true))
  }

  @discardableResult
  public func receive(url: URL) -> Result<ReceivedLink, LinkRefusal> {
    route(intake.receive(url: url))
  }

  @discardableResult
  public func receive(userActivity: NSUserActivity) -> Result<ReceivedLink, LinkRefusal> {
    guard userActivity.activityType == NSUserActivityTypeBrowsingWeb else { return .failure(.unknownRoute) }
    return route(intake.receive(handoff: userActivity.webpageURL))
  }

  private func route(_ result: Result<ReceivedLink, LinkRefusal>) -> Result<ReceivedLink, LinkRefusal> {
    switch result {
    case .failure(let refusal):
      lastRefusal = refusal
      return result
    case .success(let received):
      if case .open(let url) = received.link, !recentOpens.admit(url.url, at: now()) {
        lastRefusal = .duplicate
        return .failure(.duplicate)
      }
      linkEpoch += 1
      if received.origin == .defaultBrowser { openedAsDefaultBrowser = true }
      if shell.isOnboarding, !received.link.isInbox {
        heldLink = received
      } else {
        dispatch(received)
      }
      return result
    }
  }

  private func dispatch(_ received: ReceivedLink) {
    if !received.link.isInbox, !launchLinks.isEmpty || (received.needsOpenCore && core.isOpening) {
      launchLinks.append(received)
      return
    }
    perform(received)
  }

  private func perform(_ received: ReceivedLink) {
    switch received.link {
    case .search(let query):
      if let query, received.origin.actsForThePerson, searchNow(query) { return }
      send(.openSearch(SearchSession(anchor: nil, query: query ?? "", incognito: isIncognito)))
    case .voiceSearch:
      isIncognito = false
      if canSearchByVoice() {
        send(.presentCover(.voiceSearch))
      } else {
        send(.openSearch(SearchSession(anchor: nil, incognito: false)))
      }
    case .incognito:
      isIncognito = true
      send(.openSearch(SearchSession(anchor: nil, incognito: true)))
    case .open(let url):
      send(.dismissAll)
      openRouted(url)
    case .tab(let id):
      if hydrationPending { refreshTabs() }
      openTab(id: id, origin: received.origin)
    case .macTabs:
      send(isSyncEnabled() ? .present(.spaces) : .present(.settings(page: "sync")))
    case .downloads:
      send(.closeSearch)
      send(.present(.library(.downloads)))
    case .inbox:
      guard received.origin.actsForThePerson else {
        lastRefusal = .badParameter
        return
      }
      let epoch = linkEpoch
      let received = now()
      ingestOutbox { [weak self] report in
        guard let self, report.applied > 0, !self.shell.isOnboarding, self.isStillCurrent(epoch: epoch, receivedAt: received) else { return }
        self.send(.dismissAll)
        self.send(.openDeck)
      }
    }
  }

  @discardableResult
  public func openRouted(_ url: ValidatedUrl) -> AirTrafficTarget? {
    let target = airTraffic?.target(for: url.url)
    switch target {
    case .incognito:
      openPage(url, settingIncognito: true)
    case .space(let spaceID):
      guard openPage(url, settingIncognito: false), let tabID = tabs.selectedId else { return target }
      if !moveTabToSpace(tabID, spaceID) { toasts.show(.spaceUnavailable()) }
    case nil:
      openPage(url, settingIncognito: false)
    }
    return target
  }

  @discardableResult
  private func openPage(_ url: ValidatedUrl, settingIncognito incognito: Bool) -> Bool {
    let previous = isIncognito
    isIncognito = incognito
    guard openPage(url, isPrivate: incognito) else {
      isIncognito = previous
      return false
    }
    return true
  }

  private func isStillCurrent(epoch: Int, receivedAt: ContinuousClock.Instant) -> Bool {
    epoch == linkEpoch && now() - receivedAt <= Self.linkDeadline
  }

  private func searchNow(_ query: String) -> Bool {
    guard let omnibox = core.omnibox else { return false }
    let resolved = omnibox.resolve("?" + query)
    guard !resolved.isEmpty, let url = try? core.validateExternalUrl(resolved, source: .deepLinkSigned), url.kind == .web else { return false }
    isIncognito = false
    send(.dismissAll)
    openPage(url)
    return true
  }

  private func openTab(id: String, origin: LinkOrigin) {
    if let open = tabs.tabs.first(where: { $0.id == id }) {
      guard !open.isPrivate || origin.actsForThePerson else {
        lastRefusal = .badParameter
        return
      }
      isIncognito = open.isPrivate
      send(.dismissAll)
      selectTab(id: id)
      return
    }
    guard origin.actsForThePerson else {
      lastRefusal = .badParameter
      return
    }
    guard restoreArchivedTab(id) else { return }
    isIncognito = false
    send(.dismissAll)
    refreshTabs()
    send(.showSelectedTab(hasPage: tabs.selected?.hasPage == true))
  }

  public func ingestOutbox(then finished: @escaping (OutboxReport) -> Void = { _ in }) {
    let core = core
    background.run(named: "ardia.inbox") { [weak self] in
      do throws(CoreError) {
        let report = try await core.ingestOutboxReport()
        self?.outboxWaiting = report.waiting
        if report.applied > 0 { self?.refreshTabs() }
        finished(report)
        if report.needsSyncCycle || (report.waiting > 0 && self?.isSyncEnabled() == true) {
          await core.runSyncCycle()
        }
      } catch {
        self?.reportStorage(error)
      }
    }
  }

  public func scenePhaseChanged(_ phase: ScenePhase) {
    let previous = scenePhase
    scenePhase = phase
    switch phase {
    case .background:
      linkEpoch += 1
      checkpoint(named: "ardia.checkpoint")
    case .active where previous == .background:
      refreshTabs()
    default:
      break
    }
  }

  public func protectedDataWillBecomeUnavailable() {
    checkpoint(named: "ardia.checkpoint.locking")
  }

  public func didReceiveMemoryWarning() {
    memoryWarnings += 1
    core.trimMemory()
  }

  public func forgetSession() {
    tabs = core.tabsSnapshot()
    isIncognito = false
    restoredSurface = nil
    send(.dismissAll)
    send(.showSelectedTab(hasPage: false))
  }

  public func refreshTabs() {
    guard hydrationPending || core.tabsRevision != tabs.revision else { return }
    reloadTabs()
  }

  private func reloadTabs() {
    let next = core.tabsSnapshot()
    guard next != tabs else { return }
    tabs = next
    send(.tabsChanged(selectedHasPage: next.selected?.hasPage == true))
  }

  public func listen() async {
    for await event in core.events() {
      handle(event)
    }
  }

  public func handle(_ event: CoreEvent) {
    switch event {
    case .resync:
      hydrate()
      refreshSpaceScope()
    case .spacesChanged:
      refreshSpaceScope()
    case .tabsChanged(let revision):
      if hydrationPending || revision > tabs.revision { refreshTabs() }
    case .storageProblem(let code):
      if !core.isOpening, !launchLinks.isEmpty { hydrate() }
      toasts.show(.storageProblem(code))
    case .outboxWaiting(let count):
      outboxWaiting = count
    case .historyChanged, .iconsUnlisted, .bookmarksChanged, .downloadsChanged, .settingsChanged, .outboxIngested, .outboxDropped:
      break
    }
  }

  private func hydrate() {
    let opening = core.isOpening
    reloadTabs()
    if !opening {
      stopAwaitingHydration()
      let links = launchLinks
      launchLinks.removeAll()
      if shell.isOnboarding {
        heldLink = heldLink ?? links.last
      } else {
        links.forEach(perform)
      }
    }
    guard hydrationPending, tabs.revision > 0 || !tabs.tabs.isEmpty else { return }
    hydrationPending = false
    let wanted = restoredSurface ?? (tabs.selected?.hasPage == true ? .browsing : .start)
    restoredSurface = nil
    guard shell.surface == .start, shell.search == nil, !shell.isOnboarding else { return }
    switch wanted {
    case .deck: send(.openDeck)
    case .browsing: send(.showSelectedTab(hasPage: tabs.selected?.hasPage == true))
    case .start: break
    }
  }

  public var restoration: ShellRestoration {
    ShellRestoration(surface: shell.surface, sheet: shell.sheet, onboardingStep: onboardingStep)
  }

  public func restore(_ restoration: ShellRestoration?) {
    guard let restoration else { return }
    onboardingStep = restoration.onboardingStep
    restoredSurface = restoration.surface
    let hasPage = tabs.selected?.hasPage == true
    switch restoration.surface {
    case .deck: send(.openDeck)
    case .browsing, .start: send(.showSelectedTab(hasPage: hasPage))
    }
    if let sheet = restoration.sheet { send(.present(sheet)) }
  }

  public func apply(_ options: LaunchOptions) {
    if options.onboarding { send(.beginOnboarding) }
    if let surface = options.surface {
      switch surface {
      case .deck: send(.openDeck)
      case .browsing: selectTab(id: tabs.tabs.first?.id)
      case .start: selectTab(id: nil)
      }
    }
    if let sheet = options.sheet { send(.present(sheet)) }
    if options.incognito { isIncognito = true }
    if let search = options.search { send(.openSearch(SearchSession(anchor: search.anchor, query: search.query, incognito: isIncognito))) }
    if let toast = options.demoToast() {
      toasts.show(toast)
      if options.demo { toasts.hold() }
    }
  }

  private func checkpoint(named name: String) {
    let core = core
    background.run(named: name) { [weak self] in
      do throws(CoreError) {
        try await core.checkpoint()
      } catch {
        self?.reportStorage(error)
      }
    }
  }

  private func reportStorage(_ error: CoreError) {
    switch error {
    case .storage, .closed, .internal:
      toasts.show(.unsavedChanges())
    case .invalidInput, .tooLarge, .sync, .cancelled:
      break
    }
  }
}
