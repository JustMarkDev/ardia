import Foundation

public nonisolated enum PageSummaryOutcome: Hashable, Sendable {
  case summary(String)
  case notLoaded
  case unavailable(String)
}
