import Foundation

nonisolated public struct DaySection<Item: Identifiable & Hashable & Sendable>: Identifiable, Hashable, Sendable where Item.ID: Sendable {
  public let id: String
  public let title: String
  public let items: [Item]
}

nonisolated public enum DayStyle: Sendable {
  case archive
  case history
}

nonisolated public enum DaySections {
  public static func group<Item: Identifiable & Hashable & Sendable>(
    _ items: [Item],
    date: (Item) -> Date,
    now: Date,
    calendar: Calendar,
    locale: Locale,
    style: DayStyle
  ) -> [DaySection<Item>] where Item.ID: Sendable {
    var order: [Date] = []
    var buckets: [Date: [Item]] = [:]
    for item in items.sorted(by: { date($0) > date($1) }) {
      let day = calendar.startOfDay(for: date(item))
      if buckets[day] == nil { order.append(day) }
      buckets[day, default: []].append(item)
    }
    return order.map { day in
      DaySection(id: String(Int(day.timeIntervalSince1970)), title: title(for: day, now: now, calendar: calendar, locale: locale, style: style), items: buckets[day] ?? [])
    }
  }

  public static func title(for day: Date, now: Date, calendar: Calendar, locale: Locale, style: DayStyle) -> String {
    let today = calendar.startOfDay(for: now)
    let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: day), to: today).day ?? 0
    if days == 0 { return "Today" }
    if days == 1 { return "Yesterday" }
    var format = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: calendar.timeZone)
    if days >= 2, days <= 6 { return day.formatted(format.weekday(.wide)) }
    switch style {
    case .history:
      format = format.weekday(.wide).month(.wide).day()
      return day.formatted(format)
    case .archive:
      let sameYear = calendar.component(.year, from: day) == calendar.component(.year, from: now)
      format = sameYear ? format.month(.wide).day() : format.month(.wide).day().year()
      return day.formatted(format)
    }
  }
}
