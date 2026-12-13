#if os(iOS)
  import SwiftUI

  struct MacTabRow: View {
    let tab: SystemTab

    var body: some View {
      HStack(spacing: 10) {
        ZStack {
          RoundedRectangle(cornerRadius: 5, style: .continuous).fill(.fill.secondary)
          Text(verbatim: tab.host?.first.map { String($0).uppercased() } ?? "")
            .font(.system(size: 12, weight: .semibold, design: .rounded))
            .foregroundStyle(.secondary)
        }
        .frame(width: 22, height: 22)
        .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: tab.displayTitle)
            .font(.subheadline.weight(.medium))
            .foregroundStyle(.primary)
            .lineLimit(1)
          if let host = tab.host {
            Text(verbatim: host)
              .font(.caption2)
              .foregroundStyle(.secondary)
              .lineLimit(1)
          }
        }
        Spacer(minLength: 0)
      }
      .contentShape(.rect)
    }
  }
#endif
