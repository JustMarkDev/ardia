import Foundation

public nonisolated struct SpotlightFingerprints: Hashable, Sendable {
  public struct Change: Hashable, Sendable {
    public var indexed: [String]
    public var removed: [String]
    public var resetsIndex: Bool

    public var isEmpty: Bool { indexed.isEmpty && removed.isEmpty && !resetsIndex }
  }

  public static let defaultsKey = "system.spotlight.tabs"
  public static let bookmarksKey = "system.spotlight.bookmarks"
  public static let limit = 1000

  public var values: [String: String]

  public init(values: [String: String]) {
    self.values = values
  }

  public static func indexable(_ tabs: [IntentTab]) -> [IntentTab] {
    var seen = Set<String>()
    return Array(
      tabs.sorted(by: TabRanking.isMoreRecent)
        .filter { LinkRules.isCleanID($0.id) && WebLink.clean($0.url) != nil && seen.insert($0.id).inserted }
        .prefix(limit)
    )
  }

  public static func of(_ tabs: [IntentTab]) -> SpotlightFingerprints {
    of(entries: indexable(tabs).map { ($0.id, [$0.displayTitle, $0.url]) })
  }

  public static func of(entries: [(id: String, parts: [String])]) -> SpotlightFingerprints {
    SpotlightFingerprints(
      values: Dictionary(entries.prefix(limit).map { ($0.id, fingerprint($0.parts)) }, uniquingKeysWith: { first, _ in first }))
  }

  public static func change(from previous: SpotlightFingerprints?, to current: SpotlightFingerprints) -> Change {
    guard let previous else {
      return Change(indexed: current.values.keys.sorted(), removed: [], resetsIndex: true)
    }
    let indexed = current.values.filter { previous.values[$0.key] != $0.value }.keys.sorted()
    let removed = previous.values.keys.filter { current.values[$0] == nil }.sorted()
    return Change(indexed: indexed, removed: removed, resetsIndex: false)
  }

  public static func fingerprint(_ tab: IntentTab) -> String {
    fingerprint([tab.displayTitle, tab.url])
  }

  static func fingerprint(_ parts: [String]) -> String {
    var hash: UInt64 = 0xCBF2_9CE4_8422_2325
    for byte in parts.joined(separator: "\u{1}").utf8 {
      hash ^= UInt64(byte)
      hash = hash &* 0x0000_0100_0000_01B3
    }
    return String(hash, radix: 16)
  }

  public static func load(from defaults: UserDefaults, key: String = defaultsKey) -> SpotlightFingerprints? {
    guard let stored = defaults.dictionary(forKey: key) as? [String: String], stored.count <= limit else { return nil }
    return SpotlightFingerprints(values: stored)
  }

  public func save(to defaults: UserDefaults, key: String = defaultsKey) {
    defaults.set(values, forKey: key)
  }
}
