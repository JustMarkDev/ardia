import Foundation

nonisolated public struct ContentRuleListSpec: Hashable, Sendable {
  public static let longestJSON = 16 * 1024 * 1024
  public static let longestIdentifier = 96

  public let identifier: String
  public let version: String
  public let json: String

  public init?(identifier: String, version: String, json: String) {
    guard Self.isValidIdentifier(identifier), Self.isValidIdentifier(version), json.utf8.count <= Self.longestJSON else { return nil }
    self.identifier = identifier
    self.version = version
    self.json = json
  }

  public var storeIdentifier: String { identifier + "-" + version }

  public static func isValidIdentifier(_ text: String) -> Bool {
    !text.isEmpty && text.utf8.count <= longestIdentifier
      && text.unicodeScalars.allSatisfy { $0.isASCII && (CharacterSet.alphanumerics.contains($0) || "-_.".unicodeScalars.contains($0)) }
  }
}

public protocol ContentRuleSource: AnyObject {
  var storePrefix: String? { get }
  func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec]
  func json(for identifier: String) async -> String?
  func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool
}

extension ContentRuleSource {
  public var storePrefix: String? { nil }
  public func json(for identifier: String) async -> String? { nil }
}

public final class NoContentRules: ContentRuleSource {
  public init() {}
  public func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] { [] }
  public func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool { true }
}
