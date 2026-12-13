#if canImport(UIKit)
import UIKit
import UniformTypeIdentifiers

public enum LinkPasteboard {
  public static let privateLifetime: TimeInterval = 120

  public static func items(for url: URL) -> [[String: Any]] {
    [[UTType.url.identifier: url, UTType.utf8PlainText.identifier: url.absoluteString]]
  }

  public static func options(isPrivate: Bool, now: Date = .now) -> [UIPasteboard.OptionsKey: Any] {
    isPrivate ? [.localOnly: true, .expirationDate: now.addingTimeInterval(privateLifetime)] : [:]
  }

  public static func copy(_ url: URL, isPrivate: Bool, to pasteboard: UIPasteboard = .general) {
    if isPrivate {
      pasteboard.setItems(items(for: url), options: options(isPrivate: true))
    } else {
      pasteboard.url = url
    }
  }
}
#endif
