import ArdiaSystem
import Foundation

public nonisolated struct IntentSpace: Hashable, Sendable, Identifiable {
  public let id: String
  public let name: String
  public let symbol: String?

  public init?(id: String, name: String, symbol: String?) {
    guard let cleanID = IntentInput.spaceID(id) else { return nil }
    self.id = cleanID
    let trimmed = LinkRules.label(name, limit: 80)
    self.name = trimmed.isEmpty ? String(localized: "Space") : trimmed
    self.symbol = symbol.flatMap { $0.utf8.count <= 64 && $0.unicodeScalars.allSatisfy { $0.isASCII && $0.value > 0x20 } ? $0 : nil }
  }

  public static func known(_ ids: [String], in spaces: [IntentSpace]) -> [IntentSpace] {
    let wanted = Set(ids.compactMap(IntentInput.spaceID))
    return spaces.filter { wanted.contains($0.id) }
  }

  public static func matching(_ text: String, in spaces: [IntentSpace]) -> [IntentSpace] {
    let needle = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !needle.isEmpty else { return spaces }
    return spaces.filter { $0.name.localizedStandardContains(needle) }
  }
}

public struct SpaceHooks {
  public var spaces: () -> [IntentSpace]
  public var current: () -> String?
  public var select: (String) -> Bool
  public var showTabs: () -> Void

  public init(spaces: @escaping () -> [IntentSpace], current: @escaping () -> String?, select: @escaping (String) -> Bool, showTabs: @escaping () -> Void) {
    self.spaces = spaces
    self.current = current
    self.select = select
    self.showTabs = showTabs
  }
}
