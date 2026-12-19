import ArdiaDesign
import Foundation

nonisolated public struct SpaceLink: Identifiable, Hashable, Sendable {
  public var id: String
  public var url: String
  public var title: String
  public var host: String

  public init(id: String, url: String, title: String, host: String) {
    self.id = id
    self.url = url
    self.title = title
    self.host = host
  }

  public var displayTitle: String { title.isEmpty ? host : title }
}

nonisolated public enum DeviceKind: Hashable, Sendable {
  case phone
  case laptop
  case desktop

  public var systemImage: String {
    switch self {
    case .phone: "iphone"
    case .laptop: "laptopcomputer"
    case .desktop: "desktopcomputer"
    }
  }

  public static func mac(named name: String) -> DeviceKind {
    let desktops = ["imac", "mac mini", "macmini", "mac studio", "macstudio", "mac pro", "macpro"]
    let folded = name.lowercased()
    return desktops.contains { folded.contains($0) } && !folded.contains("macbook") ? .desktop : .laptop
  }

  var place: String {
    switch self {
    case .phone: String(localized: "On your iPhone")
    case .laptop, .desktop: String(localized: "On your Mac")
    }
  }
}

nonisolated public struct SpaceDevice: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var kind: DeviceKind
  public var links: [SpaceLink]
  public var lastSeen: Date?

  public init(id: String, name: String, kind: DeviceKind, links: [SpaceLink], lastSeen: Date? = nil) {
    self.id = id
    self.name = name
    self.kind = kind
    self.links = links
    self.lastSeen = lastSeen
  }

  public func menuTitle(now: Date) -> String {
    seen(now: now).map { "\(name) · \($0)" } ?? name
  }

  public func sectionTitle(showsName: Bool, now: Date) -> String {
    switch (showsName, seen(now: now)) {
    case (true, let when?): "\(name) · \(when)"
    case (true, nil): name
    case (false, let when?): when
    case (false, nil): kind.place
    }
  }

  public func spokenTitle(showsName: Bool, now: Date) -> String {
    let place = showsName ? name : kind.place
    return seen(now: now).map { "\(place), \($0)" } ?? place
  }

  public static func namesShown(among devices: [SpaceDevice]) -> Set<String> {
    let crowded = Dictionary(grouping: devices, by: \.kind).filter { $0.value.count > 1 }.keys
    return Set(devices.filter { crowded.contains($0.kind) }.map(\.id))
  }

  private func seen(now: Date) -> String? {
    guard let lastSeen else { return nil }
    if now.timeIntervalSince(lastSeen) < 60 { return String(localized: "just now") }
    return lastSeen.formatted(.relative(presentation: .numeric, unitsStyle: .narrow))
  }

  public static let collapsedLimit = 8

  public func shown(expanded: Bool) -> [SpaceLink] {
    expanded || links.count <= Self.collapsedLimit + 1 ? links : Array(links.prefix(Self.collapsedLimit))
  }

  public var needsShowAll: Bool { links.count > Self.collapsedLimit + 1 }
}

nonisolated public struct SpaceFolder: Identifiable, Hashable, Sendable {
  public var id: String
  public var title: String
  public var links: [SpaceLink]

  public init(id: String, title: String, links: [SpaceLink]) {
    self.id = id
    self.title = title
    self.links = links
  }
}

nonisolated public struct SpaceNode: Identifiable, Hashable, Sendable {
  public static let mostDepth = 16

  public var id: String
  public var title: String
  public var link: SpaceLink?
  public var children: [SpaceNode]

  public init(link: SpaceLink) {
    self.id = link.id
    self.title = link.displayTitle
    self.link = link
    self.children = []
  }

  public init(id: String, title: String, children: [SpaceNode]) {
    self.id = id
    self.title = title
    self.link = nil
    self.children = children
  }

  public var isGroup: Bool { link == nil }

  public var displayTitle: String { title.isEmpty && isGroup ? "Untitled Folder" : title }
}

nonisolated public struct SpaceTreeRow: Identifiable, Hashable, Sendable {
  public var id: String
  public var node: SpaceNode
  public var depth: Int
  public var isOpen: Bool

  public static func rows(_ nodes: [SpaceNode], open: Set<String>, parent: String = "", depth: Int = 0) -> [SpaceTreeRow] {
    guard depth < SpaceNode.mostDepth else { return [] }
    var rows: [SpaceTreeRow] = []
    for node in nodes {
      let id = "\(parent)/\(node.id)"
      let isOpen = node.isGroup && open.contains(id)
      rows.append(SpaceTreeRow(id: id, node: node, depth: depth, isOpen: isOpen))
      if isOpen { rows += Self.rows(node.children, open: open, parent: id, depth: depth + 1) }
    }
    return rows
  }
}

nonisolated public struct SpacePage: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var symbol: String?
  public var look: SpaceLook
  public var pinned: [SpaceLink]
  public var folders: [SpaceFolder]
  public var pinnedTabs: [SpaceNode]
  public var bookmarks: [SpaceNode]
  public var devices: [SpaceDevice]

  public init(
    id: String, name: String, symbol: String? = nil, look: SpaceLook, pinned: [SpaceLink] = [], folders: [SpaceFolder] = [],
    pinnedTabs: [SpaceNode] = [], bookmarks: [SpaceNode] = [], devices: [SpaceDevice] = []
  ) {
    self.id = id
    self.name = name
    self.symbol = symbol
    self.look = look
    self.pinned = pinned
    self.folders = folders
    self.pinnedTabs = pinnedTabs
    self.bookmarks = bookmarks
    self.devices = devices
  }

  public func pinnedRows(open: Set<String>) -> [SpaceTreeRow] {
    pinned.map { SpaceTreeRow(id: "tile/\($0.id)", node: SpaceNode(link: $0), depth: 0, isOpen: false) }
      + SpaceTreeRow.rows(pinnedTabs, open: open, parent: "pinned")
  }

  public func bookmarkRows(open: Set<String>) -> [SpaceTreeRow] {
    SpaceTreeRow.rows(bookmarks, open: open, parent: "bookmarks")
  }

  public var activeDevices: [SpaceDevice] {
    devices.filter { !$0.links.isEmpty }
  }

  public func selectedDevice(id: String?) -> SpaceDevice? {
    let active = activeDevices
    if let id, let match = active.first(where: { $0.id == id }) { return match }
    return active.first(where: { $0.kind != .phone }) ?? active.first
  }

  public func openLinks(forDevice id: String?) -> [SpaceLink] {
    guard let id else { return activeDevices.flatMap(\.links) }
    return activeDevices.first { $0.id == id }?.links ?? []
  }

  public var isEmpty: Bool {
    pinned.isEmpty && folders.isEmpty && pinnedTabs.isEmpty && bookmarks.isEmpty && devices.allSatisfy(\.links.isEmpty)
  }
}

nonisolated public enum SyncAttention: Hashable, Sendable {
  case folderMissing
  case locked
  case conflict
  case storageFull
  case offline

  public var systemImage: String {
    switch self {
    case .folderMissing: "folder.badge.questionmark"
    case .locked: "lock.fill"
    case .conflict: "exclamationmark.arrow.triangle.2.circlepath"
    case .storageFull: "exclamationmark.icloud"
    case .offline: "wifi.slash"
    }
  }

  public var message: String {
    switch self {
    case .folderMissing: "Ardia can’t find the sync folder."
    case .locked: "Unlock your iPhone to sync."
    case .conflict: "Your Mac and iPhone disagree about some changes."
    case .storageFull: "Your iCloud storage is full."
    case .offline: "You’re offline. Changes sync when you’re back online."
    }
  }
}

nonisolated public enum SpacesSync: Hashable, Sendable {
  case off
  case connecting
  case on(attention: SyncAttention?)
}

nonisolated public struct SpacesState: Hashable, Sendable {
  public var sync: SpacesSync
  public var pages: [SpacePage]
  public var currentId: String?

  public init(sync: SpacesSync, pages: [SpacePage] = [], currentId: String? = nil) {
    self.sync = sync
    self.pages = pages
    self.currentId = currentId
  }

  public var availableDevices: [SpaceDevice] {
    var seen: Set<String> = []
    var result: [SpaceDevice] = []
    for page in pages {
      for device in page.activeDevices where seen.insert(device.id).inserted {
        result.append(device)
      }
    }
    return result
  }

  public func selectedDevice(id: String?) -> SpaceDevice? {
    let devices = availableDevices
    if let id, let match = devices.first(where: { $0.id == id }) { return match }
    return devices.first(where: { $0.kind != .phone }) ?? devices.first
  }
}
