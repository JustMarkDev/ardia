import ArdiaDesign
import Foundation

public nonisolated enum PreviewUrlGate {
  public static let longestUrl = 32 * 1024
  public static let longestPaste = 64 * 1024

  static let blockedTopLevel: Set<String> = ["javascript", "data", "blob", "file", "vbscript", "view-source"]
  static let externalAppSchemes: Set<String> = ["mailto", "tel", "telprompt", "sms", "facetime", "facetime-audio", "maps", "imessage"]
  static let internalSchemes: Set<String> = AppIdentity.knownURLSchemes.union(["about"])

  public static func validate(_ text: String, source: UrlSource) throws(CoreError) -> ValidatedUrl {
    let limit = source == .pasted ? longestPaste : longestUrl
    guard text.utf8.count <= limit else { throw .tooLarge(field: "url", limit: UInt64(limit)) }
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { throw .invalidInput(field: "url", reason: .empty) }
    let joined = source.isTypedByPerson ? trimmed.filter { !"\t\n\r".contains($0) } : trimmed
    guard !joined.unicodeScalars.contains(where: isRefusedScalar) else {
      throw .invalidInput(field: "url", reason: .controlCharacters)
    }
    let candidate = source.isTypedByPerson ? try typedCandidate(joined) : joined
    guard let scheme = scheme(of: candidate) else { throw .invalidInput(field: "url", reason: .malformed) }
    if blockedTopLevel.contains(scheme) { throw .invalidInput(field: "url", reason: .blockedScheme) }
    if internalSchemes.contains(scheme) {
      guard source.isTypedByPerson else { throw .invalidInput(field: "url", reason: .internalPageFromOutside) }
      return ValidatedUrl(url: candidate, kind: .internal, fromAnotherApp: false, display: display(candidate))
    }
    if externalAppSchemes.contains(scheme) {
      guard source.isTypedByPerson else { throw .invalidInput(field: "url", reason: .unsupportedScheme) }
      return ValidatedUrl(url: candidate, kind: .externalApp(scheme: scheme), fromAnotherApp: false, display: display(candidate))
    }
    guard scheme == "http" || scheme == "https" else { throw .invalidInput(field: "url", reason: .unsupportedScheme) }
    guard var components = URLComponents(string: candidate) else { throw .invalidInput(field: "url", reason: .malformed) }
    guard let host = components.host, !host.isEmpty else { throw .invalidInput(field: "url", reason: .missingHost) }
    components.user = nil
    components.password = nil
    guard let url = components.string, url.utf8.count <= longestUrl else {
      throw .invalidInput(field: "url", reason: .malformed)
    }
    return ValidatedUrl(url: url, kind: .web, fromAnotherApp: source.isFromAnotherApp, display: display(url))
  }

  public static func display(_ url: String) -> DisplayUrl {
    let components = URLComponents(string: url)
    let host = components?.host ?? ""
    let shown = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    return DisplayUrl(text: shown.isEmpty ? url : shown, host: host, hostUnicode: host, hostIsLookalike: false, isSecure: components?.scheme == "https")
  }

  static func isRefusedScalar(_ scalar: Unicode.Scalar) -> Bool {
    if scalar.properties.generalCategory == .control { return true }
    switch scalar.value {
    case 0x061C, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x2069: return true
    default: return false
    }
  }

  static func scheme(of text: String) -> String? {
    guard let colon = text.firstIndex(of: ":") else { return nil }
    let scheme = text[..<colon]
    guard let first = scheme.first, first.isASCII, first.isLetter,
      scheme.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "+-.".contains($0)) })
    else { return nil }
    return scheme.lowercased()
  }

  static func typedCandidate(_ text: String) throws(CoreError) -> String {
    if let scheme = scheme(of: text) {
      if blockedTopLevel.contains(scheme) { throw .invalidInput(field: "url", reason: .blockedScheme) }
      if text.contains("://") || internalSchemes.contains(scheme) || externalAppSchemes.contains(scheme) { return text }
    }
    guard !text.contains(" "), text.contains(".") else { throw .invalidInput(field: "url", reason: .malformed) }
    return "https://" + text
  }
}
