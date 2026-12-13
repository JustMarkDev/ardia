import Foundation

nonisolated public struct DeckDemoPlan: Hashable, Sendable {
  public var tabs: Int?
  public var incognito = 0
  public var grid = false
  public var spaces = false
  public var incognitoSide = false
  public var received = false
  public var snapshots = true

  public init() {}

  public init?(arguments: [String]) {
    guard let flag = arguments.firstIndex(of: "-ArdiaDeck"), arguments.indices.contains(flag + 1) else { return nil }
    self.init(steps: arguments[flag + 1])
  }

  public init(steps: String) {
    for step in steps.split(separator: ",").map({ $0.trimmingCharacters(in: .whitespaces).lowercased() }) {
      let parts = step.split(separator: ":", maxSplits: 1).map(String.init)
      let value = parts.count > 1 ? Int(parts[1]) : nil
      switch parts.first ?? "" {
      case "many": tabs = min(max(value ?? 60, 0), 500)
      case "one": tabs = 1
      case "two": tabs = 2
      case "empty": tabs = 0
      case "incognito": incognito = min(max(value ?? 3, 0), 50)
      case "grid": grid = true
      case "spaces": spaces = true
      case "private": incognitoSide = true
      case "received": received = true
      case "plain": snapshots = false
      default: break
      }
    }
  }
}
