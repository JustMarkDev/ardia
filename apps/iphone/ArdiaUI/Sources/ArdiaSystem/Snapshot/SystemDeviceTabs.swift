import Foundation

public nonisolated struct SystemDeviceTabs: Codable, Hashable, Identifiable, Sendable {
  public var device: SystemMac
  public var tabs: [SystemTab]

  public var id: String { device.id }

  public init(device: SystemMac, tabs: [SystemTab]) {
    self.device = device
    self.tabs = tabs
  }
}
