import ArdiaDesign
import ArdiaSystem
import SwiftUI

struct SnippetGallery: View {
  static let route = "summary-snippet"

  var body: some View {
    VStack {
      PageSummarySnippet(
        title: "The Best Way to Brew Pour-Over Coffee at Home",
        url: URL(string: "https://www.example.com/coffee"),
        lines: [
          "Use about one gram of coffee for every sixteen grams of water.",
          "Grind medium-fine, close to table salt.",
          "Let the grounds bloom for thirty seconds before the main pour.",
          "Pour in slow circles and aim to finish in about three minutes.",
        ],
        openTab: OpenTabIntent()
      )
      .background(.regularMaterial, in: .rect(cornerRadius: 32))
      .padding(Spacing.tight)
      Spacer()
    }
    .background(.background.secondary)
  }
}
