import ArdiaSystem
import SwiftUI
import WidgetKit

nonisolated struct PhoneTabsEntry: TimelineEntry {
  var date: Date
  var snapshot: SystemSnapshot
  var key: LinkKey?
  var relevance: TimelineEntryRelevance?
}

nonisolated struct PhoneTabsProvider: TimelineProvider {
  let sample: (SystemSnapshot) -> Bool

  func placeholder(in context: Context) -> PhoneTabsEntry {
    PhoneTabsEntry(date: .now, snapshot: SystemDemo.phoneTabs, key: nil)
  }

  func getSnapshot(in context: Context, completion: @escaping (PhoneTabsEntry) -> Void) {
    let stored = SnapshotStore.shared?.load() ?? .empty
    let snapshot = context.isPreview && sample(stored) ? SystemDemo.phoneTabs : stored
    completion(PhoneTabsEntry(date: .now, snapshot: snapshot, key: WidgetLinkKey.current()))
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<PhoneTabsEntry>) -> Void) {
    let snapshot = SnapshotStore.shared?.load() ?? .empty
    let entry = PhoneTabsEntry(
      date: .now, snapshot: snapshot, key: WidgetLinkKey.current(),
      relevance: TimelineEntryRelevance(score: sample(snapshot) ? 0 : 1, duration: 60 * 60))
    completion(Timeline(entries: [entry], policy: WidgetLinkKey.policy(for: entry.key)))
  }
}

struct RecentTabsWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "RecentTabs", provider: PhoneTabsProvider { $0.recentTabs.isEmpty }) { entry in
      RecentTabsWidgetView(entry: entry)
    }
    .configurationDisplayName("Recent Tabs")
    .description("The tabs you used most recently.")
    .supportedFamilies([.systemSmall, .systemMedium])
  }
}

struct RecentTabsWidgetView: View {
  let entry: PhoneTabsEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    RecentTabsWidgetContent(snapshot: entry.snapshot, size: family == .systemSmall ? .small : .medium, key: entry.key)
      .containerBackground(for: .widget) { WidgetPalette.plainBackground }
  }
}

struct PinnedSitesWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "PinnedSites", provider: PhoneTabsProvider { $0.pinnedSites.isEmpty }) { entry in
      PinnedSitesWidgetContent(snapshot: entry.snapshot, key: entry.key)
        .containerBackground(for: .widget) { WidgetPalette.plainBackground }
    }
    .configurationDisplayName("Pinned Sites")
    .description("The sites pinned in your Space.")
    .supportedFamilies([.systemMedium])
  }
}
