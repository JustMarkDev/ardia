import SwiftUI

nonisolated public enum DroppedLink {
  public static let schemes: Set<String> = ["http", "https"]

  public static func url(_ text: String) -> URL? {
    guard let url = URL(string: text), let scheme = url.scheme?.lowercased(), schemes.contains(scheme), url.host() != nil else { return nil }
    return url
  }

  public static func first(_ urls: [URL]) -> URL? {
    urls.lazy.compactMap { url($0.absoluteString) }.first
  }
}

extension View {
  @ViewBuilder
  public func draggableLink(_ text: String) -> some View {
    if let url = DroppedLink.url(text) {
      draggable(url)
    } else {
      self
    }
  }
}
