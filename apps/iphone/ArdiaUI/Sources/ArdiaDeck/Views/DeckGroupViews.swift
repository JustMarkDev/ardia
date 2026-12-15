#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct DeckGroupEditorAlert: ViewModifier {
  let deck: DeckModel

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var name = ""

  func body(content: Content) -> some View {
    content
      .alert(deck.groupEditor?.title ?? "", isPresented: shown, presenting: deck.groupEditor) { editor in
        TextField(TabGroupCopy.name, text: $name)
        Button(editor.confirm) {
          withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { deck.commitGroupEditor(editor, name: name) }
        }
        Button(TabGroupCopy.cancel, role: .cancel) { deck.groupEditor = nil }
      }
      .onChange(of: deck.groupEditor) { _, editor in
        if let editor { name = editor.initialName }
      }
  }

  private var shown: Binding<Bool> {
    Binding(
      get: { deck.groupEditor != nil },
      set: { if !$0 { deck.groupEditor = nil } }
    )
  }
}

struct DeckGroupMenuRow: View {
  let group: TabGroupEntry
  let onToggle: () -> Void
  let onRename: () -> Void
  let onUngroup: () -> Void

  @Environment(\.dynamicTypeSize) private var typeSize
  @ScaledMetric(relativeTo: .body) private var glyph: CGFloat = 24

  var body: some View {
    HStack(spacing: 0) {
      Button(action: onToggle) {
        HStack(spacing: Spacing.small) {
          Image(systemName: group.isCollapsed ? "chevron.right" : "chevron.down")
            .fontWeight(.semibold)
            .frame(width: glyph)
            .accessibilityHidden(true)
          let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(spacing: Spacing.small))
          layout {
            Text(group.name)
              .lineLimit(1)
              .frame(maxWidth: .infinity, alignment: .leading)
            Text(TabGroupCopy.tabCount(group.tabIDs.count))
              .foregroundStyle(.secondary)
              .lineLimit(1)
              .layoutPriority(1)
          }
        }
        .font(.body)
        .foregroundStyle(.primary)
        .padding(.leading, Spacing.page)
        .frame(minHeight: HitTarget.minimum)
      }
      .buttonStyle(.ardiaRow)
      .accessibilityLabel(group.name)
      .accessibilityValue(TabGroupCopy.tabCount(group.tabIDs.count))
      .accessibilityHint(group.isCollapsed ? TabGroupCopy.expand : TabGroupCopy.collapse)
      Menu {
        Button(TabGroupCopy.rename, systemImage: "pencil", action: onRename)
        Button(group.isCollapsed ? TabGroupCopy.expand : TabGroupCopy.collapse, systemImage: group.isCollapsed ? "rectangle.expand.vertical" : "rectangle.compress.vertical", action: onToggle)
        Button(TabGroupCopy.ungroup, systemImage: "rectangle.stack.badge.minus", action: onUngroup)
      } label: {
        Image(systemName: "ellipsis.circle")
          .foregroundStyle(.secondary)
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
          .contentShape(.rect)
      }
      .menuOrder(.fixed)
      .accessibilityLabel(String(localized: "\(group.name) Options"))
    }
    .padding(.trailing, Spacing.hairline)
  }
}
#endif
