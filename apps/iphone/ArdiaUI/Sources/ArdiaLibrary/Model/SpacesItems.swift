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
}

nonisolated public struct SpaceDevice: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var kind: DeviceKind
  public var links: [SpaceLink]

  public init(id: String, name: String, kind: DeviceKind, links: [SpaceLink]) {
    self.id = id
    self.name = name
    self.kind = kind
    self.links = links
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

nonisolated public struct SpacePage: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var symbol: String?
  public var look: SpaceLook
  public var pinned: [SpaceLink]
  public var folders: [SpaceFolder]
  public var devices: [SpaceDevice]

  public init(id: String, name: String, symbol: String? = nil, look: SpaceLook, pinned: [SpaceLink] = [], folders: [SpaceFolder] = [], devices: [SpaceDevice] = []) {
    self.id = id
    self.name = name
    self.symbol = symbol
    self.look = look
    self.pinned = pinned
    self.folders = folders
    self.devices = devices
  }

  public var isEmpty: Bool { pinned.isEmpty && folders.isEmpty && devices.allSatisfy(\.links.isEmpty) }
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
}
