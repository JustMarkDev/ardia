import AppIntents
import ArdiaDesign
import ArdiaSystem
import SwiftUI

struct PageSummarySnippet: View {
  let title: String
  let url: URL?
  let lines: [String]
  let openTab: OpenTabIntent?

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.page) {
      HStack(spacing: Spacing.small) {
        Favicon(image: nil, pageURL: url?.absoluteString, isPrivate: false, size: FaviconSize.shareHeader)
        VStack(alignment: .leading, spacing: Spacing.scale[2]) {
          Text(title)
            .textRole(.label)
            .lineLimit(2)
          if let host = url.flatMap({ WebLink.host(of: $0.absoluteString) }) {
            Text(host)
              .textRole(.supporting)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .lineLimit(1)
          }
        }
      }
      VStack(alignment: .leading, spacing: Spacing.tight) {
        ForEach(lines.enumerated(), id: \.offset) { _, line in
          HStack(alignment: .firstTextBaseline, spacing: Spacing.tight) {
            Text(verbatim: "•")
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .accessibilityHidden(true)
            Text(line)
              .fixedSize(horizontal: false, vertical: true)
          }
        }
      }
      .textRole(.body)
      if let openTab {
        Button(intent: openTab) {
          Label("Open Tab", systemImage: "arrow.up.forward.square")
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.bordered)
        .controlSize(.large)
      }
    }
    .padding(Spacing.page)
  }
}

#Preview("Summary Snippet") {
  PageSummarySnippet(
    title: "The Best Way to Brew Pour-Over Coffee at Home",
    url: URL(string: "https://www.example.com/coffee"),
    lines: [
      "Use a 1:16 ratio of coffee to water by weight.",
      "Grind medium-fine, about like table salt.",
      "Bloom the grounds for 30 seconds before the main pour.",
    ],
    openTab: nil
  )
}
