import Foundation

public nonisolated enum WebLink {
  public static func clean(_ text: String) -> String? {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, trimmed.utf8.count <= LinkRules.longestLink,
      !trimmed.unicodeScalars.contains(where: { LinkRules.isLineBreakOrControl($0) || LinkRules.isBidiControl($0) }),
      var components = URLComponents(string: trimmed), let scheme = components.scheme?.lowercased(),
      scheme == "http" || scheme == "https", let host = components.host, !host.isEmpty
    else { return nil }
    components.scheme = scheme
    components.user = nil
    components.password = nil
    guard let url = components.url?.absoluteString, url.utf8.count <= LinkRules.longestLink else { return nil }
    return url
  }

  public static func host(of url: String) -> String? {
    guard let host = URLComponents(string: url)?.host?.lowercased(), !host.isEmpty else { return nil }
    return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
  }
}
