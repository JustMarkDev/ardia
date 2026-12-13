import Foundation
import UIKit

struct DefaultBrowserStatus: Codable, Hashable {
  static let storageKey = "ardia.defaultBrowserStatus"
  static let askEvery: TimeInterval = 92 * 24 * 60 * 60
  static let retryAfterFailure: TimeInterval = 24 * 60 * 60

  var lastKnown: Bool?
  var nextAsk: Date?

  static var standard: DefaultBrowserStatus {
    load(from: .standard)
  }

  static func load(from defaults: UserDefaults) -> DefaultBrowserStatus {
    guard let data = defaults.data(forKey: storageKey), let status = try? JSONDecoder().decode(Self.self, from: data) else { return DefaultBrowserStatus() }
    return status
  }

  func save(to defaults: UserDefaults = .standard) {
    guard let data = try? JSONEncoder().encode(self) else { return }
    defaults.set(data, forKey: Self.storageKey)
  }

  mutating func record(isDefault: Bool) {
    lastKnown = isDefault
  }

  mutating func refresh(at now: Date, ask: () throws -> Bool) {
    if let nextAsk, now < nextAsk { return }
    do {
      lastKnown = try ask()
      nextAsk = now.addingTimeInterval(Self.askEvery)
    } catch {
      nextAsk = Self.retryDate(from: error) ?? now.addingTimeInterval(Self.retryAfterFailure)
    }
  }

  static func retryDate(from error: any Error) -> Date? {
    let error = error as NSError
    guard error.domain == UIApplication.CategoryDefaultError.errorDomain else { return nil }
    return error.userInfo[UIApplication.CategoryDefaultError.retryAvailableDateErrorKey] as? Date
  }
}
