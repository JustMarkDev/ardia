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
  let onGroup: (DeckGroupCommand) -> Void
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
    DeckCardGroupMenu(tab: tab, groups: snapshot.groups(on: tab.isPrivate ? .incognito : .normal), onGroup: onGroup)
    Divider()
    Button("Close Tab", systemImage: "xmark", role: .destructive, action: onClose)
  }
}

struct DeckCardGroupMenu: View {
  let tab: DeckTab
  let groups: [TabGroupEntry]
  let onGroup: (DeckGroupCommand) -> Void

  var body: some View {
    Menu {
      Button(TabGroupCopy.newGroup, systemImage: "plus") { onGroup(.new) }
      let others = groups.filter { $0.id != tab.groupID }
      if !others.isEmpty {
        Divider()
        ForEach(others) { group in
          Button(group.name) { onGroup(.add(group.id)) }
        }
      }
    } label: {
      Label(TabGroupCopy.addToGroup, systemImage: "rectangle.stack.badge.plus")
    }
    if tab.groupID != nil {
      Button(TabGroupCopy.removeFromGroup, systemImage: "rectangle.stack.badge.minus") { onGroup(.remove) }
    }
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
