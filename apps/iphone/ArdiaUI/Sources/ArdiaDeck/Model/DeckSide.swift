nonisolated public enum DeckSide: String, Hashable, Sendable, CaseIterable {
  case normal
  case incognito

  public var isIncognito: Bool { self == .incognito }

  public var toggled: DeckSide { self == .normal ? .incognito : .normal }
}
