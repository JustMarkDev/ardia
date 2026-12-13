import Foundation

public nonisolated struct ReceivedTabNotice: Hashable, Sendable {
  public var title: String
  public var url: String
  public var device: String
  public var deviceID: String
  public var spaceID: String?

  public init(title: String, url: String, device: String, deviceID: String, spaceID: String?) {
    self.title = title
    self.url = url
    self.device = device
    self.deviceID = deviceID
    self.spaceID = spaceID
  }
}
