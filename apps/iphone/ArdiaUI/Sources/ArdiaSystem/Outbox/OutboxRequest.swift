import Foundation

public nonisolated enum OutboxRequest: Hashable, Sendable {
  case open(url: String)
  case addTab(url: String, title: String, spaceId: String?)
  case sendToMac(url: String, title: String, deviceId: String, spaceId: String?)

  public var url: String {
    switch self {
    case .open(let url), .addTab(let url, _, _), .sendToMac(let url, _, _, _): url
    }
  }
}
