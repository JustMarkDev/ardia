#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  struct ShareTargetRow<Mark: View>: View {
    let title: Text
    let done: Bool
    @ViewBuilder var mark: Mark
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 28

    private var markSide: CGFloat { min(side, 44) }

    var body: some View {
      HStack(spacing: Spacing.small) {
        mark
          .font(.system(size: markSide * 0.55, weight: .semibold))
          .foregroundStyle(.tint)
          .frame(width: markSide, height: markSide)
          .accessibilityHidden(true)
        title
          .foregroundStyle(SemanticColor.text.scheme.style)
        Spacer(minLength: 0)
        if done {
          Image(systemName: "checkmark")
            .textRole(.label)
            .foregroundStyle(.tint)
            .transition(.symbolEffect)
            .accessibilityLabel(Text("Done"))
        }
      }
      .contentShape(.rect)
      .accessibilityElement(children: .combine)
      .accessibilityAddTraits(done ? .isSelected : [])
    }
  }
#endif
