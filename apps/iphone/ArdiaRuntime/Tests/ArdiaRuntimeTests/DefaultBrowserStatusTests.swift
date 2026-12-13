import Foundation
import Testing
import UIKit
@testable import ArdiaRuntime

struct DefaultBrowserStatusTests {
  struct RateLimited: Error {}

  @Test func `the system is asked once a season and the answer is kept between asks`() {
    let start = Date(timeIntervalSinceReferenceDate: 0)
    var status = DefaultBrowserStatus()
    var asks = 0
    status.refresh(at: start) { asks += 1; return true }
    status.refresh(at: start.addingTimeInterval(DefaultBrowserStatus.askEvery - 1)) { asks += 1; return false }
    #expect(asks == 1)
    #expect(status.lastKnown == true)
    status.refresh(at: start.addingTimeInterval(DefaultBrowserStatus.askEvery)) { asks += 1; return false }
    #expect(asks == 2)
    #expect(status.lastKnown == false)
  }

  @Test func `a refusal waits for the date the system names, or a day, and keeps the last answer`() {
    let start = Date(timeIntervalSinceReferenceDate: 0)
    let named = start.addingTimeInterval(3 * 24 * 60 * 60)
    var status = DefaultBrowserStatus(lastKnown: true, nextAsk: nil)
    status.refresh(at: start) {
      throw NSError(
        domain: UIApplication.CategoryDefaultError.errorDomain,
        code: UIApplication.CategoryDefaultError.rateLimited.rawValue,
        userInfo: [UIApplication.CategoryDefaultError.retryAvailableDateErrorKey: named])
    }
    #expect(status.nextAsk == named)
    #expect(status.lastKnown == true)
    status.nextAsk = nil
    status.refresh(at: start) { throw RateLimited() }
    #expect(status.nextAsk == start.addingTimeInterval(DefaultBrowserStatus.retryAfterFailure))
    #expect(status.lastKnown == true)
  }

  @Test func `the status survives a relaunch`() throws {
    let suite = "ardia.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let status = DefaultBrowserStatus(lastKnown: true, nextAsk: Date(timeIntervalSinceReferenceDate: 42))
    status.save(to: defaults)
    #expect(DefaultBrowserStatus.load(from: defaults) == status)
  }
}
