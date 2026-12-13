import ActivityKit
import ArdiaSystem
import SwiftUI
import WidgetKit

struct DownloadActivityWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DownloadActivityAttributes.self) { context in
      DownloadLockScreenView(attributes: context.attributes, state: context.state, isStale: context.isStale)
        .padding(16)
        .widgetURL(SystemLink.downloads.url())
    } dynamicIsland: { context in
      DynamicIsland {
        DynamicIslandExpandedRegion(.leading) {
          DownloadGlyph(phase: context.state.phase)
            .font(.title2)
        }
        DynamicIslandExpandedRegion(.trailing) {
          if let fraction = context.state.fraction, context.state.phase == .running {
            Text(fraction, format: .percent.precision(.fractionLength(0)))
              .font(.headline.monospacedDigit())
          }
        }
        DynamicIslandExpandedRegion(.center) {
          Text(verbatim: context.attributes.title)
            .font(.headline)
            .lineLimit(1)
        }
        DynamicIslandExpandedRegion(.bottom) {
          DownloadProgressRow(attributes: context.attributes, state: context.state, isStale: context.isStale)
        }
      } compactLeading: {
        DownloadGlyph(phase: context.state.phase)
      } compactTrailing: {
        DownloadRing(state: context.state)
      } minimal: {
        DownloadRing(state: context.state)
      }
      .widgetURL(SystemLink.downloads.url())
    }
  }
}
