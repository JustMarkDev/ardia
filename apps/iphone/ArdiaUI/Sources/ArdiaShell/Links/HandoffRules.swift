import Foundation

nonisolated public enum HandoffRules {
  public static let longestLink = 8 * 1024

  public static func webpage(_ url: URL?, isPrivate: Bool) -> URL? {
    guard !isPrivate, let url, var components = URLComponents(url: url, resolvingAgainstBaseURL: false),
      let scheme = components.scheme?.lowercased(), scheme == "http" || scheme == "https",
      let host = components.host, !host.isEmpty
    else { return nil }
    components.user = nil
    components.password = nil
    guard let clean = components.url, clean.absoluteString.utf8.count <= longestLink else { return nil }
    return clean
  }
}
