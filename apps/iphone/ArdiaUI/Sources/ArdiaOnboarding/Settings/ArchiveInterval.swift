nonisolated public enum ArchiveInterval: String, CaseIterable, Hashable, Sendable {
  case oneHour
  case fourHours
  case twelveHours
  case day
  case threeDays
  case week
  case never

  public static let standard = ArchiveInterval.day

  public var hours: Int? {
    switch self {
    case .oneHour: 1
    case .fourHours: 4
    case .twelveHours: 12
    case .day: 24
    case .threeDays: 72
    case .week: 168
    case .never: nil
    }
  }

  public var title: String {
    guard let hours else { return "Never" }
    if hours >= 24 { return "After " + Self.count(hours / 24, unit: "day") }
    return "After " + Self.count(hours, unit: "hour")
  }

  public var tip: String {
    guard hours != nil else { return "Old tabs stay open until you close them." }
    return "Old tabs archive " + title.lowercased() + "."
  }

  private static func count(_ value: Int, unit: String) -> String {
    value == 1 ? "1 \(unit)" : "\(value) \(unit)s"
  }
}
