import Foundation
import Testing
@testable import ArdiaLibrary

nonisolated struct DaySectionsTests {
  static let calendar: Calendar = {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "UTC")!
    return calendar
  }()

  static let locale = Locale(identifier: "en_US")
  static let now = Date(timeIntervalSince1970: 1_796_817_600)

  static func ago(days: Int, hours: Int = 0) -> Date {
    now.addingTimeInterval(-Double(days * 86_400 + hours * 3_600))
  }

  static func title(_ date: Date, _ style: DayStyle) -> String {
    DaySections.title(for: date, now: now, calendar: calendar, locale: locale, style: style)
  }

  @Test func `today and yesterday use words`() {
    #expect(Self.title(Self.ago(days: 0, hours: 1), .archive) == "Today")
    #expect(Self.title(Self.ago(days: 1), .history) == "Yesterday")
  }

  @Test func `the last week uses the weekday`() {
    let title = Self.title(Self.ago(days: 3), .archive)
    #expect(["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"].contains(title))
  }

  @Test func `older archive days drop the year only within this year`() {
    let thisYear = Self.title(Self.ago(days: 20), .archive)
    #expect(!thisYear.contains("20"))
    let lastYear = Self.title(Self.ago(days: 400), .archive)
    #expect(lastYear.contains("2025"))
  }

  @Test func `older history days include the weekday`() {
    let title = Self.title(Self.ago(days: 20), .history)
    #expect(title.contains(","))
  }

  @Test func `grouping keeps newest first and buckets by day`() {
    let tabs = [
      ArchivedTab(id: "a", url: "https://a.com", title: "A", host: "a.com", archivedAt: Self.ago(days: 2)),
      ArchivedTab(id: "b", url: "https://b.com", title: "B", host: "b.com", archivedAt: Self.ago(days: 0, hours: 1)),
      ArchivedTab(id: "c", url: "https://c.com", title: "C", host: "c.com", archivedAt: Self.ago(days: 0, hours: 2)),
    ]
    let sections = DaySections.group(tabs, date: \.archivedAt, now: Self.now, calendar: Self.calendar, locale: Self.locale, style: .archive)
    #expect(sections.map(\.items.count) == [2, 1])
    #expect(sections.first?.title == "Today")
    #expect(sections.first?.items.map(\.id) == ["b", "c"])
  }
}
