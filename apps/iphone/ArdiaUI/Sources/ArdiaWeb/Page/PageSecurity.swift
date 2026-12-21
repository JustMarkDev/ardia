import Foundation

nonisolated public enum PageSecurity: Hashable, Sendable {
  case none
  case secure
  case notSecure

  public static func of(url: URL?, hasOnlySecureContent: Bool, hasCertificateException: Bool, beforeFirstCommit: Bool) -> PageSecurity {
    guard let scheme = url?.scheme?.lowercased() else { return .none }
    switch scheme {
    case "http": return .notSecure
    case "https":
      if hasCertificateException { return .notSecure }
      if beforeFirstCommit { return .none }
      return hasOnlySecureContent ? .secure : .notSecure
    default: return .none
    }
  }

  public var isNotSecure: Bool { self == .notSecure }
}

nonisolated public enum PageTone: Hashable, Sendable {
  case light
  case dark

  public static let darkBelow = 0.179

  public static func of(red: Double, green: Double, blue: Double) -> PageTone {
    luminance(red: red, green: green, blue: blue) < darkBelow ? .dark : .light
  }

  public static func luminance(red: Double, green: Double, blue: Double) -> Double {
    func linear(_ channel: Double) -> Double {
      let value = min(max(channel.isFinite ? channel : 0, 0), 1)
      return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
    }
    return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
  }
}

nonisolated public enum PageHost {
  public static func barText(url: URL?, title: String) -> String {
    if let host = url?.host(percentEncoded: false), !host.isEmpty {
      return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }
    let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
    return trimmed.isEmpty ? String(localized: "New Tab") : String(trimmed.prefix(200))
  }

  public static let secondLevelSuffixes: Set<String> = ["co", "com", "net", "org", "gov", "edu", "ac", "or", "ne", "go", "gob", "nic", "ltd", "plc"]

  public static func registrable(_ host: String) -> String {
    let labels = host.split(separator: ".", omittingEmptySubsequences: false)
    guard labels.count > 2, !host.contains(":"), Double(labels.last ?? "") == nil else { return host }
    let tld = labels[labels.count - 1]
    let second = labels[labels.count - 2]
    let keep = tld.count == 2 && secondLevelSuffixes.contains(String(second)) ? 3 : 2
    return labels.suffix(keep).joined(separator: ".")
  }

  public static func fittingCandidates(_ host: String) -> [String] {
    let labels = host.split(separator: ".", omittingEmptySubsequences: false).map(String.init)
    let base = registrable(host)
    let baseCount = base.split(separator: ".", omittingEmptySubsequences: false).count
    guard labels.count > baseCount else { return [host] }
    var candidates = [host]
    for dropped in 1...(labels.count - baseCount) {
      candidates.append("…" + labels.dropFirst(dropped).joined(separator: "."))
    }
    return candidates
  }

  public static func spoken(host: String, incognito: Bool, notSecure: Bool) -> String {
    var parts: [String] = []
    if incognito { parts.append(String(localized: "Incognito")) }
    if notSecure { parts.append(String(localized: "Not Secure")) }
    parts.append(host)
    return parts.joined(separator: ", ")
  }
}
