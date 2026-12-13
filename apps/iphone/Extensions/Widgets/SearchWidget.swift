import AppIntents
import ArdiaSystem
import SwiftUI
import WidgetKit

nonisolated struct SearchEntry: TimelineEntry {
  var date: Date
  var showsBackground: Bool
  var color: String?
  var key: LinkKey?
}

nonisolated struct SearchProvider: AppIntentTimelineProvider {
  func placeholder(in context: Context) -> SearchEntry {
    SearchEntry(date: .now, showsBackground: true, color: nil, key: nil)
  }

  func snapshot(for configuration: SearchWidgetConfiguration, in context: Context) async -> SearchEntry {
    entry(for: configuration)
  }

  func timeline(for configuration: SearchWidgetConfiguration, in context: Context) async -> Timeline<SearchEntry> {
    let entry = entry(for: configuration)
    return Timeline(entries: [entry], policy: WidgetLinkKey.policy(for: entry.key))
  }

  private func entry(for configuration: SearchWidgetConfiguration) -> SearchEntry {
    let showsBackground = configuration.showBackground
    let snapshot = SnapshotStore.shared?.load() ?? .empty
    return SearchEntry(date: .now, showsBackground: showsBackground, color: snapshot.color, key: WidgetLinkKey.current())
  }
}

struct SearchWidget: Widget {
  var body: some WidgetConfiguration {
    AppIntentConfiguration(kind: "Search", intent: SearchWidgetConfiguration.self, provider: SearchProvider()) { entry in
      SearchWidgetView(entry: entry)
    }
    .configurationDisplayName("Search")
    .description("Quickly start searching.")
    .supportedFamilies([.systemSmall, .systemMedium])
  }
}

struct SearchWidgetView: View {
  let entry: SearchEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    SearchWidgetContent(size: family == .systemSmall ? .small : .medium, showsBackground: entry.showsBackground, key: entry.key)
      .widgetURL(SystemLink.search(query: nil).url(signedWith: entry.key))
      .containerBackground(for: .widget) {
        if entry.showsBackground {
          WidgetBackdrop(color: entry.color)
        } else {
          WidgetPalette.plainBackground
        }
      }
  }
}
