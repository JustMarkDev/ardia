#if os(iOS)
  import SwiftUI
  import WidgetKit

  struct MacTabsEmptyView: View {
    let title: LocalizedStringResource
    let message: LocalizedStringResource?
    let symbol: String
    let size: SystemWidgetSize

    var body: some View {
      VStack(alignment: .leading, spacing: 4) {
        HStack(alignment: .top) {
          Image(systemName: symbol)
            .font(.title2.weight(.semibold))
            .foregroundStyle(WidgetPalette.accent)
            .widgetAccentable()
            .accessibilityHidden(true)
          Spacer(minLength: 0)
          ArdiaLogoMark()
            .frame(width: 32, height: 26)
        }
        Spacer(minLength: 0)
        Text(title)
          .font(.headline)
          .foregroundStyle(.primary)
        if let message {
          Text(message)
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .lineLimit(size == .large ? 4 : 2)
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }
  }
#endif
