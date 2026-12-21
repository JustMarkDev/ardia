import Foundation

public final class SystemLinkCenter {
  public static let shared = SystemLinkCenter()
  public static let pendingLimit = 10

  public private(set) var pending: [SystemRequest] = []
  public private(set) var pendingCancels: [UUID] = []
  private var handler: ((SystemRequest) -> Void)?
  private var canceler: ((UUID) -> Void)?
  private var tabSource: () -> [IntentTab] = { [] }
  private var iconSource: (String) -> Data? = { _ in nil }
  private var unlocked: @MainActor () -> Bool = { true }

  public init() {}

  public var revealsBrowsingData: Bool { unlocked() }

  public var isInstalled: Bool { handler != nil }

  public func install(
    handler: @escaping (SystemRequest) -> Void, tabs: @escaping () -> [IntentTab], unlocked: @escaping @MainActor () -> Bool = { true }
  ) {
    self.handler = handler
    tabSource = tabs
    self.unlocked = unlocked
    let waiting = pending
    pending = []
    waiting.forEach(handler)
  }

  public func installIcons(_ icons: @escaping (String) -> Data?) {
    iconSource = icons
  }

  public func installDownloadCanceler(_ cancel: @escaping (UUID) -> Void) {
    canceler = cancel
    let waiting = pendingCancels
    pendingCancels = []
    waiting.forEach(cancel)
  }

  public func deliver(_ request: SystemRequest) {
    if let handler {
      handler(request)
      return
    }
    pending.append(request)
    if pending.count > Self.pendingLimit { pending.removeFirst(pending.count - Self.pendingLimit) }
  }

  public func cancelDownload(_ id: UUID) {
    if let canceler {
      canceler(id)
      return
    }
    guard !pendingCancels.contains(id) else { return }
    pendingCancels.append(id)
    if pendingCancels.count > Self.pendingLimit { pendingCancels.removeFirst(pendingCancels.count - Self.pendingLimit) }
  }

  public func openTabs() -> [IntentTab] {
    tabSource().filter { LinkRules.isCleanID($0.id) && WebLink.clean($0.url) != nil }
  }

  public func entity(_ tab: IntentTab) -> TabEntity {
    TabEntity(tab, icon: iconSource(tab.url))
  }
}
