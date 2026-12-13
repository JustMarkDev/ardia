import Foundation

nonisolated public struct LoginArming: Hashable, Sendable {
  public static let keptFor: TimeInterval = 60

  public private(set) var token: String
  public private(set) var document = 0
  private var focusBudget = ReportBudget(limit: 20, window: 10)
  private var submitBudget = ReportBudget(limit: 5, window: 10)

  public init(token: String = LoginArming.freshToken()) {
    self.token = token
  }

  public static func freshToken() -> String {
    var generator = SystemRandomNumberGenerator()
    return (0..<16).map { _ in String(format: "%02x", UInt8.random(in: .min ... .max, using: &generator)) }.joined()
  }

  public mutating func documentChanged() {
    document &+= 1
  }

  public mutating func accepts(_ report: LoginReport, at time: TimeInterval) -> Bool {
    switch report {
    case .focus: focusBudget.allow(at: time)
    case .blur: true
    case .submit(let armed, _, _, _): armed == token && submitBudget.allow(at: time)
    case .gone(let armed, _): armed == token
    }
  }
}
