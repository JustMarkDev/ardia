import Foundation

public nonisolated enum ShareOutboxPlan {
  public static func send(_ item: SharedItem, to mac: SystemMac, space: SystemSpace?) -> OutboxRequest? {
    guard let link = item.link, SystemText.identifier(mac.id) != nil else { return nil }
    if let space, !space.receivers.contains(mac.id) { return nil }
    return .sendToMac(url: link.url, title: LinkRules.title(item.title), deviceId: mac.id, spaceId: space?.id)
  }

  public static func add(_ item: SharedItem, space: SystemSpace?) -> OutboxRequest? {
    guard let link = item.link else { return nil }
    return .addTab(url: link.url, title: LinkRules.title(item.title), spaceId: space?.id)
  }

  public static func open(_ item: SharedItem) -> OutboxRequest? {
    item.link.map { .open(url: $0.url) }
  }
}
