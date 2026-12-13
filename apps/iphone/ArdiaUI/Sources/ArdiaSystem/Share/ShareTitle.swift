import Foundation

public nonisolated enum ShareTitle: Hashable, Sendable {
  case app
  case anyMac
  case mac(String)
}
