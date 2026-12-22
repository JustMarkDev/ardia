import AppIntents
import ArdiaShell
import ArdiaSystem
import Foundation
import SwiftUI

public final class SystemIntegration {
  public private(set) static var current: SystemIntegration?

  public let signer: AppLinkSigner
  public let icons = SiteIcons()
  public var summarizePage: ((String) async -> PageSummaryOutcome)?
  public var spaceHooks: SpaceHooks? {
    didSet { applyFocus() }
  }
  let focus = SpaceFocus()
  public var findOnPage: ((String, String) async -> Bool)?
  public var saveBookmark: ((String, String) async -> BookmarkSave)?
  public var clearHistory: ((HistorySpan) async -> Bool)?
  weak var model: AppModel?
  let router: IntentRouter
  let spotlight: SpotlightTabIndexer?
  private let voiceAvailable: () -> Bool
  private(set) var catalog: BookmarkCatalog?
  private var bookmarkIndexer: SpotlightBookmarkIndexer?
  private let indexesSpotlight: Bool
  private let indexed: () -> Void
  private var donations: Task<Void, Never>?

  init(model: AppModel, signer: AppLinkSigner, indexesSpotlight: Bool, tabsIndexed: @escaping () -> Void) {
    self.signer = signer
    self.model = model
    self.indexesSpotlight = indexesSpotlight
    indexed = tabsIndexed
    router = IntentRouter(model: model, signer: signer)
    voiceAvailable = { [weak model] in model?.canSearchByVoice() ?? false }
    spotlight = indexesSpotlight
      ? SpotlightTabIndexer(tabs: Self.tabFeed(model), icons: icons, indexed: tabsIndexed)
      : nil
  }

  @discardableResult
  public static func install(
    model: AppModel,
    signer: AppLinkSigner,
    indexesSpotlight: Bool = true,
    tabsIndexed: @escaping () -> Void = {}
  ) -> SystemIntegration {
    let integration = SystemIntegration(model: model, signer: signer, indexesSpotlight: indexesSpotlight, tabsIndexed: tabsIndexed)
    current = integration
    let router = integration.router
    let icons = integration.icons
    SystemLinkCenter.shared.install(handler: router.route, tabs: tabFeed(model), unlocked: SystemIntegration.isDeviceUnlocked)
    SystemLinkCenter.shared.installIcons { icons.cachedIcon(for: $0) }
    integration.donateTabSwitches()
    return integration
  }

  public var revealsBrowsingData: Bool { Self.isDeviceUnlocked() }

  public static func isDeviceUnlocked() -> Bool {
    #if os(iOS)
      UIApplication.shared.isProtectedDataAvailable
    #else
      true
    #endif
  }

  static func tabFeed(_ model: AppModel) -> () -> [IntentTab] {
    { [weak model] in model.map { IntentRouter.intentTabs($0.tabs) } ?? [] }
  }

  public func installBookmarks(children: @escaping BookmarkCatalog.Children) {
    let catalog = BookmarkCatalog(children: children)
    self.catalog = catalog
    if indexesSpotlight {
      bookmarkIndexer = SpotlightBookmarkIndexer(bookmarks: { await catalog.bookmarks() }, entity: { BookmarkEntity($0, icon: $1) }, icons: icons, indexed: indexed)
    }
  }

  public func bookmarksChanged() {
    catalog?.invalidate()
    bookmarkIndexer?.scheduleUpdate()
  }

  public static func focusChanged(to spaceID: String?) {
    let focus = current?.focus ?? SpaceFocus()
    focus.focusChanged(to: spaceID)
    current?.applyFocus()
  }

  public func applyFocus() {
    guard spaceHooks != nil else { return }
    focus.apply(using: spaceHooks)
  }

  public func sceneDidBecomeActive() {
    applyFocus()
    QuickActions.publish(voiceAvailable: voiceAvailable())
    spotlight?.scheduleUpdate()
    bookmarkIndexer?.scheduleUpdate()
  }

  public func sceneWillResignActive() {
    spotlight?.scheduleUpdate()
  }

  public func forgetTabs() async -> Bool {
    let suggestionsGone = (try? await IntentDonationManager.shared.deleteDonations(matching: .intentType(OpenTabIntent.self))) != nil
    let indexGone = await spotlight?.forgetAll() ?? true
    return suggestionsGone && indexGone
  }

  public func perform(_ action: QuickAction) {
    router.route(action.request)
  }

  func bookmarks() async -> [IntentBookmark] {
    await catalog?.bookmarks() ?? []
  }

  func entities(_ bookmarks: [IntentBookmark]) async -> [BookmarkEntity] {
    let rendered = await icons.prepare(bookmarks.map(\.url))
    return bookmarks.compactMap { BookmarkEntity($0, icon: rendered.icon(for: $0.url)) }
  }

  public static func visibleTab(in model: AppModel) -> EntityIdentifier? {
    guard model.shell.surface == .browsing, let tab = model.selectedTab, !tab.isPrivate, tab.hasPage,
      let id = IntentInput.tabID(tab.id), WebLink.clean(tab.url) != nil
    else { return nil }
    return EntityIdentifier(for: TabEntity.self, identifier: id)
  }

  private func donateTabSwitches() {
    guard indexesSpotlight, model != nil else { return }
    donations = Task { [weak self] in
      var last: String?
      for await selected in Observations({ [weak self] in self?.model?.selectedTab }) {
        guard let self, let tab = selected, !tab.isPrivate, tab.hasPage, tab.id != last else { continue }
        last = tab.id
        self.donateSwitch(to: tab)
      }
    }
  }

  private func donateSwitch(to tab: CoreTab) {
    guard let id = IntentInput.tabID(tab.id), WebLink.clean(tab.url) != nil else { return }
    let intent = OpenTabIntent(target: TabEntity(IntentTab(id: id, title: tab.title, url: tab.url, lastActiveMs: tab.lastActiveMs)))
    Task { _ = try? await IntentDonationManager.shared.donate(intent: intent) }
  }

  public static func debugScreen(arguments: [String]) -> AnyView? {
    #if os(iOS)
      if arguments.contains(SnippetGallery.route) { return AnyView(SnippetGallery()) }
      return SystemDebugRoute(arguments: arguments).map { AnyView(SystemDebugScreen(route: $0)) }
    #else
      return nil
    #endif
  }
}
