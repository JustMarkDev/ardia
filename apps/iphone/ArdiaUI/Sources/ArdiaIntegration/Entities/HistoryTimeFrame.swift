import AppIntents
import Foundation

@available(iOS 27.0, macOS 27.0, *)
@AppEnum(schema: .browser.clearHistoryTimeFrame)
public enum HistoryTimeFrame: String {
  case lastHour
  case today
  case todayAndYesterday
  case allTime

  public static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
    .lastHour: "Last Hour",
    .today: "Today",
    .todayAndYesterday: "Today and Yesterday",
    .allTime: "All Time",
  ]
}

public nonisolated enum HistorySpan: Hashable, Sendable {
  case lastHour
  case today
  case todayAndYesterday
  case allTime
}

@available(iOS 27.0, macOS 27.0, *)
extension HistoryTimeFrame {
  var span: HistorySpan {
    switch self {
    case .lastHour: .lastHour
    case .today: .today
    case .todayAndYesterday: .todayAndYesterday
    case .allTime: .allTime
    }
  }
}
