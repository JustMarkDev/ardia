#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

struct DeckCardMenu: View {
  let tab: DeckTab
  let snapshot: DeckSnapshot
  let onCopy: () -> Void
  let onPin: () -> Void
  let onMove: (DeckSpace) -> Void
  let onClose: () -> Void

  var body: some View {
    if let url = tab.webURL {
      Button("Copy Link", systemImage: "link", action: onCopy)
      ShareLink(item: url) {
        Label("Share", systemImage: "square.and.arrow.up")
      }
      if snapshot.syncOn, !tab.isPrivate, !tab.isPinned || snapshot.canUnpin {
        Button(action: onPin) {
          Label(tab.isPinned ? "Unpin from Mac" : "Pin to Mac", systemImage: tab.isPinned ? "star.fill" : "star")
        }
      }
      let others = snapshot.spaces.filter { $0.id != (tab.spaceId ?? snapshot.currentSpace?.id) }
      if !tab.isPrivate, !others.isEmpty {
        Menu {
          ForEach(others) { space in
            Button {
              onMove(space)
            } label: {
              Label(space.name, systemImage: space.symbol ?? "square.stack")
            }
          }
        } label: {
          Label("Move to Space", systemImage: "square.stack")
        }
      }
      Divider()
    }
    Button("Close Tab", systemImage: "xmark", role: .destructive, action: onClose)
  }
}

enum DeckPasteboard {
  static func copy(_ url: String, isPrivate: Bool) {
    #if canImport(UIKit)
    if let link = URL(string: url) { LinkPasteboard.copy(link, isPrivate: isPrivate) }
    #endif
  }
}
#endif
