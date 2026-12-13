#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckEmptyState: View {
  let side: DeckSide
  let query: String

  var body: some View {
    if !query.trimmingCharacters(in: .whitespaces).isEmpty {
      ContentUnavailableView(DeckCopy.noResults, systemImage: "magnifyingglass", description: Text(DeckCopy.noResultsMessage(query)))
    } else {
      VStack(spacing: Spacing.tight) {
        Text(side.isIncognito ? DeckCopy.noIncognitoTabs : DeckCopy.noOpenTabs)
          .font(.title3.weight(.semibold))
          .foregroundStyle(side.isIncognito ? AnyShapeStyle(Color.white.opacity(0.85)) : AnyShapeStyle(.primary))
        if side.isIncognito {
          Text(DeckCopy.incognitoEmptyMessage)
            .font(.subheadline)
            .foregroundStyle(IncognitoColors.caption.color)
            .multilineTextAlignment(.center)
        }
      }
      .padding(.horizontal, Spacing.section)
      .accessibilityElement(children: .combine)
    }
  }
}
#endif
