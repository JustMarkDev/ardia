import Foundation

nonisolated public enum DownloadName {
  public static let longest = 80
  public static let longestExtension = 16
  public static let fallback = String(localized: "Download")

  public static func shown(suggested: String?, url: URL?) -> String {
    if let suggested, case let cleaned = clean(suggested), !cleaned.isEmpty { return cleaned }
    if let url, isNamedByPath(url), case let cleaned = clean(url.lastPathComponent), !cleaned.isEmpty { return cleaned }
    return fallback
  }

  public static func clean(_ raw: String) -> String {
    var scalars = String.UnicodeScalarView()
    for scalar in raw.unicodeScalars.prefix(4096) {
      if isRefused(scalar) { continue }
      scalars.append(isSeparator(scalar) ? "-" : scalar)
    }
    var name = String(scalars).trimmingCharacters(in: .whitespacesAndNewlines)
    while name.hasPrefix(".") || name.hasPrefix("-") { name.removeFirst() }
    name = name.trimmingCharacters(in: .whitespacesAndNewlines)
    while name.hasSuffix(".") { name.removeLast() }
    return capped(name)
  }

  public static func capped(_ name: String) -> String {
    guard name.count > longest else { return name }
    let parts = split(name)
    guard let ext = parts.ext else { return String(name.prefix(longest)).trimmingCharacters(in: .whitespaces) }
    let room = longest - ext.count - 1
    return String(parts.base.prefix(room)).trimmingCharacters(in: .whitespaces) + "." + ext
  }

  public static func unique(_ name: String, taken: (String) -> Bool) -> String {
    guard taken(name) else { return name }
    let parts = split(name)
    for number in 2...9999 {
      let suffix = " \(number)"
      let base = String(parts.base.prefix(max(longest - suffix.count - (parts.ext.map { $0.count + 1 } ?? 0), 1)))
      let candidate = base + suffix + (parts.ext.map { "." + $0 } ?? "")
      if !taken(candidate) { return candidate }
    }
    return UUID().uuidString + (parts.ext.map { "." + $0 } ?? "")
  }

  static func split(_ name: String) -> (base: String, ext: String?) {
    guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return (name, nil) }
    let ext = name[name.index(after: dot)...]
    guard !ext.isEmpty, ext.count <= longestExtension, ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else {
      return (name, nil)
    }
    return (String(name[..<dot]), String(ext))
  }

  static func isNamedByPath(_ url: URL) -> Bool {
    guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return false }
    let last = url.lastPathComponent
    return !last.isEmpty && last != "/"
  }

  static func isRefused(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar.properties.generalCategory {
    case .control, .format, .lineSeparator, .paragraphSeparator, .privateUse, .surrogate, .unassigned: return true
    default: return scalar.value == 0xFFFD
    }
  }

  static func isSeparator(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar {
    case "/", "\\", ":", "*", "?", "\"", "<", ">", "|": true
    default: false
    }
  }
}

nonisolated public enum ResponseDownload {
  public static func wanted(canShow: Bool, isMainFrame: Bool, disposition: String?) -> Bool {
    guard isMainFrame else { return false }
    if let disposition, disposition.trimmingCharacters(in: .whitespaces).lowercased().hasPrefix("attachment") { return true }
    return !canShow
  }
}
