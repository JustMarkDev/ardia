import ArdiaSystem
import SwiftUI
import WidgetKit

nonisolated struct MacTabsEntry: TimelineEntry {
  var date: Date
  var snapshot: SystemSnapshot
  var key: LinkKey?
}

nonisolated struct MacTabsProvider: TimelineProvider {
  func placeholder(in context: Context) -> MacTabsEntry {
    MacTabsEntry(date: .now, snapshot: SystemDemo.macTabs, key: nil)
  }

  func getSnapshot(in context: Context, completion: @escaping (MacTabsEntry) -> Void) {
    let stored = SnapshotStore.shared?.load() ?? .empty
    let useSample = context.isPreview && stored.macTabs.allSatisfy(\.tabs.isEmpty)
    completion(MacTabsEntry(date: .now, snapshot: useSample ? SystemDemo.macTabs : stored, key: WidgetLinkKey.current()))
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<MacTabsEntry>) -> Void) {
    let entry = MacTabsEntry(date: .now, snapshot: SnapshotStore.shared?.load() ?? .empty, key: WidgetLinkKey.current())
    completion(Timeline(entries: [entry], policy: WidgetLinkKey.policy(for: entry.key)))
  }
}

struct MacTabsWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "MacTabs", provider: MacTabsProvider()) { entry in
      MacTabsWidgetView(entry: entry)
    }
    .configurationDisplayName("Mac Tabs")
    .description("The tabs you have open in Ardia on your Mac.")
    .supportedFamilies([.systemMedium, .systemLarge])
  }
}

struct MacTabsWidgetView: View {
  let entry: MacTabsEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    MacTabsWidgetContent(snapshot: entry.snapshot, size: family == .systemLarge ? .large : .medium, key: entry.key)
      .containerBackground(for: .widget) { WidgetPalette.plainBackground }
  }
}
