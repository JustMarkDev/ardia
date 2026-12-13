import ArdiaIntegration
import ArdiaSettings

extension ClearRange {
  init(_ span: HistorySpan) {
    switch span {
    case .lastHour: self = .lastHour
    case .today: self = .today
    case .todayAndYesterday: self = .todayAndYesterday
    case .allTime: self = .allTime
    }
  }
}
