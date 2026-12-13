import ArdiaSystem
import SwiftUI
import WidgetKit

nonisolated struct LockScreenEntry: TimelineEntry {
  var date: Date
  var key: LinkKey?
}

nonisolated struct LockScreenProvider: TimelineProvider {
  func placeholder(in context: Context) -> LockScreenEntry {
    LockScreenEntry(date: .now, key: nil)
  }

  func getSnapshot(in context: Context, completion: @escaping (LockScreenEntry) -> Void) {
    completion(LockScreenEntry(date: .now, key: WidgetLinkKey.current()))
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<LockScreenEntry>) -> Void) {
    let key = WidgetLinkKey.current()
    completion(Timeline(entries: [LockScreenEntry(date: .now, key: key)], policy: WidgetLinkKey.policy(for: key)))
  }
}

struct SearchLockScreenWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "SearchLockScreen", provider: LockScreenProvider()) { entry in
      SearchLockScreenFamilies(entry: entry)
        .containerBackground(for: .widget) { Color.clear }
    }
    .configurationDisplayName("Search")
    .description("Quickly start searching.")
    .supportedFamilies([.accessoryCircular, .accessoryInline])
  }
}

struct SearchLockScreenFamilies: View {
  let entry: LockScreenEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    if family == .accessoryInline {
      SearchLockScreenInline(key: entry.key)
    } else {
      SearchLockScreenCircular(isVoice: false, key: entry.key)
    }
  }
}

struct SearchLockScreenRectangularWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "SearchLockScreenRectangular", provider: LockScreenProvider()) { entry in
      SearchLockScreenRectangular(key: entry.key)
        .containerBackground(for: .widget) { Color.clear }
    }
    .configurationDisplayName("Search the Web")
    .description("Search the web from your Lock Screen.")
    .supportedFamilies([.accessoryRectangular])
  }
}

struct VoiceSearchLockScreenWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "VoiceSearchLockScreen", provider: LockScreenProvider()) { entry in
      SearchLockScreenCircular(isVoice: true, key: entry.key)
        .containerBackground(for: .widget) { Color.clear }
    }
    .configurationDisplayName("Voice Search")
    .description("Say what you’re looking for.")
    .supportedFamilies([.accessoryCircular])
  }
}
