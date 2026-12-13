import Foundation

public nonisolated protocol ShareRecentsStore: Sendable {
  func load() -> ShareRecents
  func save(_ recents: ShareRecents)
}

public nonisolated struct DefaultsShareRecentsStore: ShareRecentsStore {
  public static let key = "share.recents"

  private let suiteName: String?

  public init(suiteName: String? = nil) {
    self.suiteName = suiteName
  }

  private var defaults: UserDefaults { suiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard }

  public func load() -> ShareRecents {
    guard let data = defaults.data(forKey: Self.key), data.count <= ShareRecents.encodedLimit,
      let recents = try? JSONDecoder().decode(ShareRecents.self, from: data)
    else { return ShareRecents() }
    return recents
  }

  public func save(_ recents: ShareRecents) {
    guard let data = try? JSONEncoder().encode(recents), data.count <= ShareRecents.encodedLimit else { return }
    defaults.set(data, forKey: Self.key)
  }
}

public nonisolated struct NoShareRecents: ShareRecentsStore {
  public init() {}
  public func load() -> ShareRecents { ShareRecents() }
  public func save(_ recents: ShareRecents) {}
}
