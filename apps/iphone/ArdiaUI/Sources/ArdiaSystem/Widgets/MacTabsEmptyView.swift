#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  struct MacTabsEmptyView: View {
    let title: LocalizedStringResource
    let message: LocalizedStringResource?
    let symbol: String
    let size: SystemWidgetSize

    var body: some View {
      VStack(alignment: .leading, spacing: Spacing.hairline) {
        HStack(alignment: .top) {
          Image(systemName: symbol)
            .textRole(.heading)
            .foregroundStyle(WidgetPalette.accent)
            .widgetAccentable()
            .accessibilityHidden(true)
          Spacer(minLength: 0)
          ArdiaLogoMark()
            .frame(width: 32, height: 26)
        }
        Spacer(minLength: 0)
        Text(title)
          .textRole(.label)
          .foregroundStyle(.primary)
        if let message {
          Text(message)
            .textRole(.supporting)
            .foregroundStyle(.secondary)
            .lineLimit(size == .large ? 4 : 2)
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }
  }
#endif
