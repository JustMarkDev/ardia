import ArdiaDesign
import SwiftUI

struct DefaultBrowserStepsCard: View {
  var body: some View {
    let lines = DefaultBrowserCopy.numbered()
    VStack(spacing: 0) {
      ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
        HStack(spacing: OnboardingLayout.browserStepGap) {
          DefaultBrowserStepIcon(index: index, count: lines.count)
          Text(line)
            .textRole(.body)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, OnboardingLayout.rowInset)
        .frame(minHeight: OnboardingLayout.browserStepHeight)
        .accessibilityElement(children: .combine)
        if index < lines.count - 1 {
          OnboardingDivider(inset: OnboardingLayout.browserDividerInset)
        }
      }
    }
    .background(OnboardingInk.groupFill.style, in: .rect(cornerRadius: Radius.card, style: .continuous))
  }
}
