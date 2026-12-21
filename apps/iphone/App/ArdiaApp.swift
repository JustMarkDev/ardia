import ArdiaBrowsing
import ArdiaDeck
import ArdiaDesign
import ArdiaDuo
import ArdiaIntegration
import ArdiaLibrary
import ArdiaOnboarding
import ArdiaPageMenu
import ArdiaRuntime
import ArdiaSearch
import ArdiaSettings
import ArdiaShell
import ArdiaStart
import ArdiaSystem
import ArdiaWeb
import SwiftUI
import UIKit

@main
struct ArdiaApp: App {
  @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
  @State private var model: AppModel
  @State private var deck: DeckController
  @State private var library: LibraryStore
  @State private var spaces: DeckSpaceDirectory
  @Environment(\.scenePhase) private var scenePhase
  private let launch: LaunchOptions
  private let systemScreen: AnyView?
  private let live: LiveServices?
  private let settings: any SettingsServices
  private let tracing: Bool

  init() {
    let arguments = ProcessInfo.processInfo.arguments
    let launch = BuildFlags.isTestBuild ? LaunchOptions(arguments: arguments) : LaunchOptions()
    let tracing = BuildFlags.isTestBuild && arguments.contains("-ArdiaLaunchTrace")
    let withoutCore = BuildFlags.isTestBuild && arguments.contains("-ArdiaNoCore")
    #if DEBUG
    if BuildFlags.isTestBuild {
      WebSession.shared.tracePageFrames = arguments.contains("-ArdiaTracePageFrames")
      WebSession.shared.skipDataDetection = arguments.contains("-ArdiaSkipDataDetection")
    }
    #endif
    let signer = AppLinkSigner()
    let opened = launch.demo || withoutCore ? nil : CoreBootstrap.runtime(tracing: tracing)
    let core: any CoreServices = opened?.0 ?? (launch.demo ? PreviewCoreServices.demo() : PreviewCoreServices())
    let model = AppModel(core: core, signer: signer, background: SystemBackgroundWork())
    let live = opened.map { runtime, paths in
      LiveServices(
        runtime: runtime, paths: paths, model: model, deviceName: UIDevice.current.name,
        offersDefaultBrowser: BuildFlags.defaultBrowserEntitled)
    }
    let snapshots = WebSession.shared.snapshots
    let deck =
      live?.makeDeck(app: model)
      ?? (BuildFlags.isTestBuild
        ? DeckDemo.controller(app: model, arguments: arguments) { snapshots.sharedThumbnails(fallingBackTo: $0) }
        : DeckController(app: model, thumbnails: snapshots.thumbnails))
    let library = live.map { LibraryStore(source: $0.library) } ?? (BuildFlags.isTestBuild ? LibraryDemo.store(arguments: arguments) : LibraryStore(source: PreviewLibrarySource()))
    if let live {
      settings = live.settings
      model.isSyncEnabled = { [weak sync = live.sync] in sync?.isEnabled ?? false }
      model.restoreArchivedTab = { [weak source = live.deckSource] id in source?.restoreClosed(id: id) ?? false }
    } else {
      let demo = DemoSettingsServices.forLaunch()
      demo.setBool(.deckGrid, deck.deck.layout == .grid)
      settings = demo
    }
    model.makeSettingsSearch = { [weak settings] in
      settings.map { SettingsSearchIndex(services: $0) }
    }
    model.canSearchByVoice = { VoiceAvailability.isAvailable }
    model.airTraffic = AirTrafficStore(matcher: LiveAirTrafficMatcher())
    model.moveTabToSpace = { tabID, spaceID in
      deck.deck.refresh()
      guard let space = deck.deck.snapshot.spaces.first(where: { $0.id == spaceID }) else { return false }
      let moved = deck.source.perform(.moveToSpace(id: tabID, spaceId: spaceID))
      deck.deck.selectSpace(space)
      deck.deck.refresh()
      return moved
    }
    live?.start()
    model.apply(launch)
    let integration = SystemIntegration.install(model: model, signer: signer, indexesSpotlight: !launch.demo) { ArdiaShortcuts.refresh() }
    if let library = live?.library {
      integration.installBookmarks { parent in
        try await library.bookmarks(parent: parent).map { BookmarkWalkNode(id: $0.id, title: $0.title, url: $0.url) }
      }
    }
    integration.summarizePage = { id in await WebSession.shared.existingTab(id)?.summaryForIntent() ?? .notLoaded }
    integration.findOnPage = { id, phrase in await WebSession.shared.find(phrase, inTab: id) }
    if let live {
      integration.saveBookmark = { url, title in await live.pageMenu.addBookmark(url: url, title: title) }
      integration.clearHistory = { timeFrame in await live.settings.run(.clearData(ClearChoice(), ClearRange(timeFrame))) }
    }
    integration.spaceHooks = SpaceHooks(
      spaces: {
        deck.deck.refresh()
        return deck.deck.snapshot.spaces.compactMap { IntentSpace(id: $0.id, name: $0.name, symbol: $0.symbol) }
      },
      current: { deck.deck.snapshot.currentSpace?.id },
      select: { id in
        guard let space = deck.deck.snapshot.spaces.first(where: { $0.id == id }) else { return false }
        deck.deck.selectSpace(space)
        return true
      },
      showTabs: { [weak model] in
        model?.send(.dismissAll)
        model?.send(.openDeck)
      }
    )
    if BuildFlags.isTestBuild, arguments.contains(SpotlightProbe.argument) { SpotlightProbe.run() }
    Task { await BrowsingLaunch.openRequestedPage(in: model, showing: launch.surface) }
    systemScreen = BuildFlags.isTestBuild ? SystemIntegration.debugScreen(arguments: ProcessInfo.processInfo.arguments) : nil
    self.launch = launch
    self.live = live
    if live == nil { NotificationsDemo.start(model: model, arguments: arguments) }
    self.tracing = tracing
    _model = State(initialValue: model)
    _deck = State(initialValue: deck)
    _library = State(initialValue: library)
    _spaces = State(initialValue: DeckSpaceDirectory(deck: deck))
  }

  private var mediaPreferences: MediaPreferences {
    guard let settings = live?.settings else { return MediaPreferences() }
    return MediaPreferences(
      keepsPlaying: settings.bool(.keepsPlaying),
      autoPictureInPicture: settings.bool(.autoPictureInPicture),
      miniPlayer: settings.bool(.miniPlayer),
      skipSeconds: settings.number(.mediaSkipSeconds)
    )
  }

  private var duoPageEdge: DuoMetrics.CardEdge {
    guard let settings = live?.settings else { return DuoMetrics.wideCardEdge(pageBorder: true, cornerRadius: Double(DuoMetrics.cardRadius)) }
    return DuoMetrics.wideCardEdge(pageBorder: settings.bool(.pageBorder), cornerRadius: settings.number(.pageCornerRadius))
  }

  var body: some Scene {
    WindowGroup {
      Group {
        if let systemScreen {
          systemScreen
        } else {
          RootView(model: model, features: .ardia)
            .environment(deck)
            .environment(library)
            .environment(\.searchGlassClarity, live?.settings.number(.glassClarity) ?? 0.5)
            .chromeGlassClarity(live?.settings.number(.glassClarity) ?? 0.5)
            .environment(\.deckTransition, deck.transition)
            .environment(\.settingsServices, settings)
            .environment(\.mediaPreferences, mediaPreferences)
            .environment(\.onboardingSettings, live?.onboarding)
            .environment(\.pageMenuSource, live?.pageMenu)
            .environment(\.designSystemGallery, BuildFlags.isTestBuild ? .designSystemGallery : nil)
            .environment(\.spaceDirectory, spaces)
            .environment(\.tabCleanup, deck.deck)
            .environment(\.tabGrouping, deck.deck)
            .environment(\.duoPageEdge, duoPageEdge)
            .readsScreenLayout(forced: BuildFlags.isTestBuild ? DuoCanvas.mode(defaults: .standard) : nil)
            .modifier(VisibleTabEntity(model: model))
            .modifier(DeckWarmup(controller: deck, selectedId: model.tabs.selectedId))
        }
      }
      .preferredColorScheme(
        launch.scheme.map { $0 == .dark ? .dark : .light }
          ?? model.preferredDark.map { $0 ? .dark : .light }
      )
      .onChange(of: model.preferredDark, initial: true) { _, dark in
        guard launch.scheme == nil else { return }
        let style: UIUserInterfaceStyle = dark.map { $0 ? .dark : .light } ?? .unspecified
        UIView.performWithoutAnimation {
          for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            scene.windows.forEach { $0.overrideUserInterfaceStyle = style }
          }
        }
      }
      .onAppear {
        let tracing = tracing
        LaunchTrace.mark("first-view", printing: tracing)
        DispatchQueue.main.async { LaunchTrace.mark("first-frame", printing: tracing) }
      }
      .onChange(of: scenePhase, initial: true) { _, phase in live?.scenePhaseChanged(phase) }
      .onChange(of: settings.bool(.deckGrid), initial: true) { _, grid in deck.deck.layout = grid ? .grid : .stack }
      .onChange(of: mediaPreferences, initial: true) { _, preferences in WebSession.shared.mediaPreferences = preferences }
      .onChange(of: live?.settings.bool(.miniPlayerEverySpace) ?? false, initial: true) { _, everySpace in model.miniPlayerEverySpace = everySpace }
    }
    .commands { BrowserCommands(keys: BrowserKeyCommands(controller: deck)) }
  }
}

private struct LiveStart: View {
  @Environment(DeckController.self) private var deck

  var body: some View {
    let commands = BrowserKeyCommands(controller: deck)
    StartRoot(reopenClosedTab: commands.isEnabled(.reopenClosedTab) ? { commands.perform(.reopenClosedTab) } : nil)
  }
}

extension ShellFeatures {
  static let ardia = ShellFeatures(
    start: { AnyView(LiveStart()) },
    browsing: { AnyView(DuoSurface(.browsing) { BrowsingRoot() }) },
    deck: { AnyView(DuoSurface(.deck) { DeckRoot() }) },
    search: { AnyView(SearchRoot()) },
    sheet: { route in
      switch route {
      case .pageMenu, .share:
        AnyView(PageMenuRoot(route: route) { source, site in
          CurrentSiteSettings(source: source, site: site)
        })
      case .settings, .passwordsPicker: AnyView(SettingsRoot(route: route))
      case .library, .archive, .spaces: AnyView(LibraryRoot(route: route))
      }
    },
    cover: { route in
      switch route {
      case .voiceSearch: AnyView(VoiceSearchRoot())
      case .reader, .browseForMe, .scanner: AnyView(ReaderRoot(route: route))
      }
    },
    onboarding: { AnyView(OnboardingRoot()) },
    miniPlayer: { AnyView(MiniPlayerLayer()) }
  )
}
