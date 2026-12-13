import ArdiaCoreKit
import ArdiaLibrary
import ArdiaSystem
import Foundation

nonisolated enum ViewMapping {
  static func widgetSnapshot(view: SyncView?, currentSpace: String?, now: Date = .now) -> SystemSnapshot {
    guard let view else { return SystemSnapshot(isSyncEnabled: false) }
    let macs = view.devices.filter { $0.kind == .mac && !$0.isCurrent }.map { SystemMac(id: $0.id, name: $0.name, lastSeenMs: $0.lastSeen) }
    let spaces = view.profiles.map { profile in
      SystemSpace(
        id: profile.syncId, name: profile.name, color: profile.color, icon: profile.icon, isDefault: profile.isDefault,
        isSelected: profile.syncId == currentSpace, receivers: profile.sendTargets)
    }
    let profile = view.profiles.first { $0.syncId == currentSpace } ?? view.profiles.first(where: \.isDefault) ?? view.profiles.first
    let macTabs = (profile?.deviceTabs ?? []).filter { $0.kind == .mac }.map { device in
      SystemDeviceTabs(
        device: SystemMac(id: device.deviceId, name: device.deviceName, lastSeenMs: macs.first { $0.id == device.deviceId }?.lastSeenMs),
        tabs: device.tabs.prefix(SystemSnapshot.tabLimitPerDevice).map { SystemTab(title: $0.title, url: $0.url) })
    }
    let pinned = (profile?.pinned.tiles ?? []).filter { $0.folder == nil }.map { SystemTab(title: $0.tab.title, url: $0.tab.url) }
    return SystemSnapshot(
      isSyncEnabled: true, macs: macs, spaces: spaces, macTabs: macTabs, color: profile?.color, exportedMs: now.unixMilliseconds, pinnedSites: pinned)
  }

  static func link(_ url: String, title: String, key: String) -> SpaceLink {
    let display = mobileDisplay(url)
    return SpaceLink(id: key, url: url, title: title, host: display.hostUnicode.isEmpty ? display.host : display.hostUnicode)
  }

  static func spaces(view: SyncView?, health: SyncHealth, currentSpace: String?) -> SpacesState {
    let sync: SpacesSync =
      switch health {
      case .off, .pairingLost: .off
      case .connecting: .connecting
      case .ok: .on(attention: nil)
      case .offline: .on(attention: .offline)
      case .folderProblem, .chainMissing: .on(attention: .folderMissing)
      case .needsReset: .on(attention: .conflict)
      }
    guard let view else { return SpacesState(sync: sync) }
    let pages = view.profiles.map { profile in
      let pinned = profile.pinned.tiles.filter { $0.folder == nil }.map { link($0.tab.url, title: $0.tab.title, key: $0.tab.key) }
      let folders = profile.pinned.tiles.compactMap { tile in
        tile.folder.map { SpaceFolder(id: tile.tab.key, title: tile.tab.title, links: $0.map { link($0.url, title: $0.title, key: $0.key) }) }
      }
      let devices = profile.deviceTabs.map { device in
        SpaceDevice(
          id: device.deviceId, name: device.deviceName, kind: device.kind == .phone ? .phone : .laptop,
          links: device.tabs.enumerated().map { link($1.url, title: $1.title, key: "\(device.deviceId)-\($0)") })
      }
      return SpacePage(
        id: profile.syncId, name: profile.name, symbol: profile.icon, look: LiveDeckSource.look(for: profile.color), pinned: pinned, folders: folders,
        devices: devices)
    }
    return SpacesState(sync: sync, pages: pages, currentId: currentSpace ?? view.profiles.first(where: \.isDefault)?.syncId)
  }
}
