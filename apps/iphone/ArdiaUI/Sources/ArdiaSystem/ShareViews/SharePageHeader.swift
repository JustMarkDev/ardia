#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import UIKit

  struct SharePageHeader: View {
    let item: SharedItem
    let icon: Image?
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 40

    var body: some View {
      HStack(alignment: .top, spacing: Spacing.page) {
        Group {
          if let icon {
            icon.resizable().interpolation(.high).scaledToFit()
          } else {
            Image(systemName: "globe")
              .font(.system(size: side * 0.5, weight: .medium))
              .foregroundStyle(SemanticColor.icon.scheme.style)
          }
        }
        .frame(width: side, height: side)
        .background(Color(uiColor: .tertiarySystemFill), in: ConcentricRectangle(corners: .concentric, isUniform: true))
        .clipShape(ConcentricRectangle(corners: .concentric, isUniform: true))
        .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: Spacing.scale[2]) {
          Text(verbatim: item.displayTitle)
            .textRole(.label)
            .lineLimit(3)
          if let host = item.link?.host, !host.isEmpty, host != item.displayTitle {
            Text(verbatim: host)
              .textRole(.supporting)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .lineLimit(1)
          }
        }
      }
      .accessibilityElement(children: .combine)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(Spacing.page)
      .containerShape(.rect(cornerRadius: 26, style: .continuous))
    }
  }
#endif
