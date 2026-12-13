import Foundation

public nonisolated struct SystemSnapshot: Codable, Hashable, Sendable {
  public static let currentVersion = 1
  public static let macLimit = 8
  public static let spaceLimit = 64
  public static let tabLimitPerDevice = 8
  public static let recentTabLimit = 8
  public static let pinnedSiteLimit = 8

  public var version: Int
  public var isSyncEnabled: Bool
  public var macs: [SystemMac]
  public var spaces: [SystemSpace]
  public var macTabs: [SystemDeviceTabs]
  public var color: String?
  public var exportedMs: Int64?
  public var recentTabs: [SystemTab]
  public var pinnedSites: [SystemTab]

  public init(
    isSyncEnabled: Bool = false,
    macs: [SystemMac] = [],
    spaces: [SystemSpace] = [],
    macTabs: [SystemDeviceTabs] = [],
    color: String? = nil,
    exportedMs: Int64? = nil,
    recentTabs: [SystemTab] = [],
    pinnedSites: [SystemTab] = []
  ) {
    version = Self.currentVersion
    self.isSyncEnabled = isSyncEnabled
    self.macs = macs
    self.spaces = spaces
    self.macTabs = macTabs
    self.color = color
    self.exportedMs = exportedMs
    self.recentTabs = recentTabs
    self.pinnedSites = pinnedSites
  }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    version = try container.decode(Int.self, forKey: .version)
    isSyncEnabled = try container.decodeIfPresent(Bool.self, forKey: .isSyncEnabled) ?? false
    macs = try container.decodeIfPresent([SystemMac].self, forKey: .macs) ?? []
    spaces = try container.decodeIfPresent([SystemSpace].self, forKey: .spaces) ?? []
    macTabs = try container.decodeIfPresent([SystemDeviceTabs].self, forKey: .macTabs) ?? []
    color = try container.decodeIfPresent(String.self, forKey: .color)
    exportedMs = try container.decodeIfPresent(Int64.self, forKey: .exportedMs)
    recentTabs = try container.decodeIfPresent([SystemTab].self, forKey: .recentTabs) ?? []
    pinnedSites = try container.decodeIfPresent([SystemTab].self, forKey: .pinnedSites) ?? []
  }

  public static let empty = SystemSnapshot()

  public func spaces(receivedBy macId: String) -> [SystemSpace] {
    spaces.filter { $0.receivers.contains(macId) }
  }

  public func sanitized() -> SystemSnapshot {
    var copy = self
    var seenMacs = Set<String>()
    copy.macs = Array(macs.compactMap { $0.sanitized() }.filter { seenMacs.insert($0.id).inserted }.prefix(Self.macLimit))
    let known = Set(copy.macs.map(\.id))
    var seenSpaces = Set<String>()
    copy.spaces = Array(spaces.compactMap { $0.sanitized(knownMacs: known) }.filter { seenSpaces.insert($0.id).inserted }.prefix(Self.spaceLimit))
    var seenDevices = Set<String>()
    copy.macTabs = Array(
      macTabs.compactMap { group -> SystemDeviceTabs? in
        guard let device = group.device.sanitized(), seenDevices.insert(device.id).inserted else { return nil }
        let tabs = SystemText.unique(group.tabs.compactMap { $0.sanitized() })
        return SystemDeviceTabs(device: device, tabs: Array(tabs.prefix(Self.tabLimitPerDevice)))
      }
      .prefix(Self.macLimit)
    )
    copy.color = color.flatMap(SystemText.color)
    copy.recentTabs = Array(SystemText.unique(recentTabs.compactMap { $0.sanitized() }.filter { $0.tabID != nil }).prefix(Self.recentTabLimit))
    copy.pinnedSites = Array(SystemText.unique(pinnedSites.compactMap { $0.sanitized() }.map { SystemTab(title: $0.title, url: $0.url) }).prefix(Self.pinnedSiteLimit))
    return copy
  }
}
