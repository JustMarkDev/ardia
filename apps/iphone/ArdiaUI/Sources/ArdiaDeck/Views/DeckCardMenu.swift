#if os(iOS)
import ArdiaDesign
import ArdiaShell
import UIKit

enum DeckCardMenu {
  static func menu(for tab: DeckTab, snapshot: DeckSnapshot, actions: DeckCardActions, share: @escaping (URL) -> Void) -> UIMenu {
    var sections: [UIMenuElement] = []
    if let url = tab.webURL {
      sections.append(UIMenu(options: .displayInline, children: linkItems(for: tab, url: url, snapshot: snapshot, actions: actions, share: share)))
    }
    sections.append(UIMenu(options: .displayInline, children: groupItems(for: tab, groups: snapshot.groups(on: tab.isPrivate ? .incognito : .normal), actions: actions)))
    sections.append(UIMenu(options: .displayInline, children: [
      UIAction(title: String(localized: "Close Tab"), image: UIImage(systemName: "xmark"), attributes: .destructive) { _ in actions.close(tab) },
    ]))
    return UIMenu(children: sections)
  }

  private static func linkItems(for tab: DeckTab, url: URL, snapshot: DeckSnapshot, actions: DeckCardActions, share: @escaping (URL) -> Void) -> [UIMenuElement] {
    var items: [UIMenuElement] = [
      UIAction(title: String(localized: "Copy Link"), image: UIImage(systemName: "link")) { _ in actions.copy(tab) },
      UIAction(title: String(localized: "Share"), image: UIImage(systemName: "square.and.arrow.up")) { _ in share(url) },
    ]
    if snapshot.syncOn, !tab.isPrivate, !tab.isPinned || snapshot.canUnpin {
      items.append(UIAction(
        title: tab.isPinned ? String(localized: "Unpin from Mac") : String(localized: "Pin to Mac"),
        image: UIImage(systemName: tab.isPinned ? "star.fill" : "star")
      ) { _ in actions.pin(tab) })
    }
    let others = snapshot.spaces.filter { $0.id != (tab.spaceId ?? snapshot.currentSpace?.id) }
    if !tab.isPrivate, !others.isEmpty {
      items.append(UIMenu(
        title: String(localized: "Move to Space"),
        image: UIImage(systemName: "square.stack"),
        children: others.map { space in
          UIAction(title: space.name, image: UIImage(systemName: space.symbol ?? "square.stack")) { _ in actions.move(tab, space) }
        }
      ))
    }
    return items
  }

  private static func groupItems(for tab: DeckTab, groups: [TabGroupEntry], actions: DeckCardActions) -> [UIMenuElement] {
    var choices: [UIMenuElement] = [
      UIAction(title: TabGroupCopy.newGroup, image: UIImage(systemName: "plus")) { _ in actions.group(tab, .new) },
    ]
    let others = groups.filter { $0.id != tab.groupID }
    if !others.isEmpty {
      choices.append(UIMenu(options: .displayInline, children: others.map { group in
        UIAction(title: group.name) { _ in actions.group(tab, .add(group.id)) }
      }))
    }
    var items: [UIMenuElement] = [
      UIMenu(title: TabGroupCopy.addToGroup, image: UIImage(systemName: "rectangle.stack.badge.plus"), children: choices),
    ]
    if tab.groupID != nil {
      items.append(UIAction(title: TabGroupCopy.removeFromGroup, image: UIImage(systemName: "rectangle.stack.badge.minus")) { _ in
        actions.group(tab, .remove)
      })
    }
    return items
  }
}

enum DeckPasteboard {
  static func copy(_ url: String, isPrivate: Bool) {
    if let link = URL(string: url) { LinkPasteboard.copy(link, isPrivate: isPrivate) }
  }
}
#endif
