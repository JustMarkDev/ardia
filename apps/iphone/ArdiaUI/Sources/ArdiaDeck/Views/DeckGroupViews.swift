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

  var body: some View {
    let count = TabGroupCopy.tabCount(group.tabIDs.count)
    Menu {
      Button(
        group.isCollapsed ? TabGroupCopy.expand : TabGroupCopy.collapse,
        systemImage: group.isCollapsed ? "rectangle.expand.vertical" : "rectangle.compress.vertical",
        action: onToggle
      )
      Button(TabGroupCopy.rename, systemImage: "pencil", action: onRename)
      Button(TabGroupCopy.ungroup, systemImage: "rectangle.stack.badge.minus", action: onUngroup)
    } label: {
      Label("\(group.name) · \(count)", systemImage: "rectangle.stack")
    }
    .menuOrder(.fixed)
    .accessibilityLabel(group.name)
    .accessibilityValue(count)
  }
}
#endif
