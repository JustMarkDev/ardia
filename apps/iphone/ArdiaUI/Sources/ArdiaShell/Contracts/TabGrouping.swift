import Observation
import SwiftUI

nonisolated public struct TabGroupEntry: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var isCollapsed: Bool
  public var isPrivate: Bool
  public var tabIDs: [String]

  public init(id: String, name: String, isCollapsed: Bool = false, isPrivate: Bool = false, tabIDs: [String]) {
    self.id = id
    self.name = name
    self.isCollapsed = isCollapsed
    self.isPrivate = isPrivate
    self.tabIDs = tabIDs
  }
}

nonisolated public struct TabGroupSlot: Hashable, Sendable {
  public var tabID: String
  public var group: TabGroupEntry?

  public init(tabID: String, group: TabGroupEntry?) {
    self.tabID = tabID
    self.group = group
  }

  public var startsGroup: Bool { group?.tabIDs.first == tabID }
}

nonisolated public enum TabGroupLayout {
  public static func scoped(_ groups: [TabGroupEntry], to tabIDs: [String]) -> [TabGroupEntry] {
    let shown = Set(tabIDs)
    return groups.compactMap { group in
      var scoped = group
      scoped.tabIDs = tabIDs.filter { group.tabIDs.contains($0) && shown.contains($0) }
      return scoped.tabIDs.isEmpty ? nil : scoped
    }
  }

  public static func arranged(_ tabIDs: [String], groups: [TabGroupEntry], atLastMember: Bool) -> [TabGroupSlot] {
    guard atLastMember else { return arranged(tabIDs, groups: groups) }
    return arranged(tabIDs.reversed(), groups: groups).reversed().map { slot in
      var group = slot.group
      group?.tabIDs.reverse()
      return TabGroupSlot(tabID: slot.tabID, group: group)
    }
  }

  public static func arranged(_ tabIDs: [String], groups: [TabGroupEntry]) -> [TabGroupSlot] {
    let scoped = scoped(groups, to: tabIDs)
    var groupOf: [String: TabGroupEntry] = [:]
    for group in scoped {
      for id in group.tabIDs where groupOf[id] == nil { groupOf[id] = group }
    }
    var placed: Set<String> = []
    var slots: [TabGroupSlot] = []
    for id in tabIDs {
      guard let group = groupOf[id] else {
        slots.append(TabGroupSlot(tabID: id, group: nil))
        continue
      }
      guard placed.insert(group.id).inserted else { continue }
      for member in group.tabIDs { slots.append(TabGroupSlot(tabID: member, group: group)) }
    }
    return slots
  }

  public static func newlyGrouped(before: [TabGroupEntry], after: [TabGroupEntry]) -> [String: String] {
    let was = Set(before.flatMap(\.tabIDs))
    var grouped: [String: String] = [:]
    for group in after {
      for id in group.tabIDs where !was.contains(id) && grouped[id] == nil { grouped[id] = group.id }
    }
    return grouped
  }

  public static func stillTidied(_ groups: [TabGroupEntry], tidied: [String: String]) -> [String] {
    var groupOf: [String: String] = [:]
    for group in groups {
      for id in group.tabIDs where groupOf[id] == nil { groupOf[id] = group.id }
    }
    return tidied.keys.filter { groupOf[$0] == tidied[$0] }.sorted()
  }
}

@MainActor
public protocol TabGrouping: AnyObject, Observable {
  func tabGroups(among tabIDs: [String]) -> [TabGroupEntry]
  func createTabGroup(name: String, tabIDs: [String])
  func renameTabGroup(id: String, name: String)
  func setTabGroupCollapsed(id: String, collapsed: Bool)
  func addTabs(_ tabIDs: [String], toGroup id: String)
  func removeTabsFromGroups(_ tabIDs: [String])
  func ungroupTabGroup(id: String)
  func tidyTabs(_ tabIDs: [String])
}

nonisolated public enum TabGroupCopy {
  public static let tidyTabs = String(localized: "Tidy Tabs")
  public static let newGroup = String(localized: "New Group…")
  public static let newGroupTitle = String(localized: "New Group")
  public static let addToGroup = String(localized: "Add to Group")
  public static let removeFromGroup = String(localized: "Remove from Group")
  public static let rename = String(localized: "Rename Group…")
  public static let renameTitle = String(localized: "Rename Group")
  public static let ungroup = String(localized: "Ungroup")
  public static let collapse = String(localized: "Collapse Group")
  public static let expand = String(localized: "Expand Group")
  public static let name = String(localized: "Name")
  public static let save = String(localized: "Save")
  public static let create = String(localized: "Create")
  public static let createFailed = String(localized: "Couldn’t create the tab group.")
  public static let cancel = String(localized: "Cancel")
  public static let nothingToTidy = String(localized: "Nothing to Tidy")
  public static let tidyHint = String(localized: "Groups tabs from the same site. Nothing is closed.")

  public static func grouped(_ count: Int) -> String {
    count == 1 ? String(localized: "Grouped 1 Tab") : String(localized: "Grouped \(count) Tabs")
  }

  public static func tabCount(_ count: Int) -> String {
    count == 1 ? String(localized: "1 tab") : String(localized: "\(count) tabs")
  }

  public static func siteKey(host: String) -> String {
    let lower = host.lowercased()
    return lower.hasPrefix("www.") ? String(lower.dropFirst(4)) : lower
  }

  public static func suggestedName(host: String) -> String {
    let parts = host.split(separator: ".").map(String.init)
    let label: String
    switch parts.count {
    case 0: label = ""
    case 1: label = parts[0]
    default:
      let second = parts[parts.count - 2]
      label = parts.count > 2 && second.count <= 3 && parts[parts.count - 1].count <= 2 ? parts[parts.count - 3] : second
    }
    guard let first = label.first else { return newGroupTitle }
    return first.uppercased() + label.dropFirst()
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var tabGrouping: (any TabGrouping)?
}
