#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  struct ShareLinkRow: View {
    let link: CheckedLink

    var body: some View {
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        Text(verbatim: link.host.isEmpty ? link.url : link.host)
          .foregroundStyle(SemanticColor.text.scheme.style)
        Text(verbatim: link.url)
          .textRole(.caption)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(1)
          .truncationMode(.middle)
      }
    }
  }
#endif
