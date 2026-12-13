nonisolated public enum ArchiveInterval: String, CaseIterable, Hashable, Sendable, Identifiable {
  case oneHour
  case fourHours
  case twelveHours
  case day
  case threeDays
  case week
  case never

  public static let `default` = ArchiveInterval.day

  public var id: String { rawValue }

  public var title: String {
    switch self {
    case .oneHour: "After 1 hour"
    case .fourHours: "After 4 hours"
    case .twelveHours: "After 12 hours"
    case .day: "After 1 day"
    case .threeDays: "After 3 days"
    case .week: "After 7 days"
    case .never: "Never"
    }
  }

  public var systemImage: String? {
    switch self {
    case .oneHour: "clock"
    case .day: "calendar"
    case .never: "infinity"
    case .fourHours, .twelveHours, .threeDays, .week: nil
    }
  }
}
