#if os(iOS)
  import SwiftUI

  struct ShareLinkRow: View {
    let link: CheckedLink

    var body: some View {
      VStack(alignment: .leading, spacing: 2) {
        Text(verbatim: link.host.isEmpty ? link.url : link.host)
          .foregroundStyle(Color.primary)
        Text(verbatim: link.url)
          .font(.footnote)
          .foregroundStyle(.secondary)
          .lineLimit(1)
          .truncationMode(.middle)
      }
    }
  }
#endif
