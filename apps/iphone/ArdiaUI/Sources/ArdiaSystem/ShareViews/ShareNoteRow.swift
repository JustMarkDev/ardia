#if os(iOS)
  import SwiftUI

  struct ShareNoteRow: View {
    let note: ShareNote

    var body: some View {
      Label {
        VStack(alignment: .leading, spacing: 2) {
          Text(note.title).foregroundStyle(Color.primary)
          Text(note.detail).font(.footnote).foregroundStyle(.secondary)
        }
      } icon: {
        Image(systemName: note.symbol).foregroundStyle(.secondary)
      }
      .accessibilityElement(children: .combine)
    }
  }
#endif
