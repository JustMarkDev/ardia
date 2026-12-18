#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  struct ShareNoteRow: View {
    let note: ShareNote

    var body: some View {
      Label {
        VStack(alignment: .leading, spacing: Spacing.scale[2]) {
          Text(note.title).foregroundStyle(SemanticColor.text.scheme.style)
          Text(note.detail).textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
        }
      } icon: {
        Image(systemName: note.symbol).foregroundStyle(SemanticColor.icon.scheme.style)
      }
      .accessibilityElement(children: .combine)
    }
  }
#endif
