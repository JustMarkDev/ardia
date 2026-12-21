#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  struct MacTabRow: View {
    let tab: SystemTab

    var body: some View {
      HStack(spacing: 10) {
        ZStack {
          RoundedRectangle(cornerRadius: 5, style: .continuous).fill(.fill.secondary)
          Text(verbatim: tab.host?.first.map { String($0).uppercased() } ?? "")
            .textRole(.tiny).fontWeight(.semibold).fontDesign(.rounded)
            .dynamicTypeSize(.large)
            .foregroundStyle(.secondary)
        }
        .frame(width: 22, height: 22)
        .privacySensitive()
        .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: tab.displayTitle)
            .textRole(.supporting).fontWeight(.medium)
            .foregroundStyle(.primary)
            .lineLimit(1)
          if let host = tab.host {
            Text(verbatim: host)
              .textRole(.badge).fontWeight(.regular)
              .foregroundStyle(.secondary)
              .lineLimit(1)
          }
        }
        .privacySensitive()
        Spacer(minLength: 0)
      }
      .contentShape(.rect)
    }
  }
#endif
