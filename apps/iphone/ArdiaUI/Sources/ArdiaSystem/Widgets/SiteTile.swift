#if os(iOS)
  import SwiftUI
  import WidgetKit

  struct SiteTile: View {
    let tab: SystemTab
    var side: CGFloat = 22

    var body: some View {
      ZStack {
        RoundedRectangle(cornerRadius: side * 0.24, style: .continuous).fill(.fill.secondary)
        Text(verbatim: tab.initial)
          .font(.system(size: side * 0.55, weight: .semibold, design: .rounded))
          .foregroundStyle(.secondary)
      }
      .frame(width: side, height: side)
      .privacySensitive()
      .widgetAccentable()
      .accessibilityHidden(true)
    }
  }

  extension SystemTab {
    var initial: String {
      displayTitle.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? ""
    }
  }
#endif
