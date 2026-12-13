nonisolated enum TabCountText {
  static let mostCounted = 99

  static func shown(_ count: Int) -> String {
    count > mostCounted ? "\(mostCounted)+" : String(count)
  }
}
