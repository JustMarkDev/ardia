import Foundation

nonisolated public enum ElementZapSelector {
  public static let longest = 512
  public static let mostPerHost = 100
  static let refused: Set<Character> = ["{", "}", ";", "<", ">", "\\", "`", "@"]
  static let cssWhitespace = CharacterSet(charactersIn: " \t\n\u{0C}\r")

  public static func sanitized(_ selector: String) -> String? {
    let trimmed = selector.trimmingCharacters(in: cssWhitespace)
    guard !trimmed.isEmpty, trimmed.utf8.count <= longest else { return nil }
    guard trimmed.unicodeScalars.allSatisfy({ $0 == " " || (0x21...0x7E).contains($0.value) }) else { return nil }
    guard !trimmed.contains(where: refused.contains), !trimmed.contains("/*"), !trimmed.contains("*/") else { return nil }
    return balanced(trimmed) ? trimmed : nil
  }

  static func balanced(_ selector: String) -> Bool {
    var open: [Character] = []
    var quote: Character?
    for character in selector {
      if let current = quote {
        if character == current { quote = nil }
        continue
      }
      switch character {
      case "\"", "'": quote = character
      case "(", "[": open.append(character)
      case ")": if open.popLast() != "(" { return false }
      case "]": if open.popLast() != "[" { return false }
      default: break
      }
    }
    return quote == nil && open.isEmpty
  }

  public static func sanitized(all selectors: [String]) -> [String] {
    var seen: Set<String> = []
    var kept: [String] = []
    for selector in selectors {
      guard let clean = sanitized(selector), seen.insert(clean).inserted else { continue }
      kept.append(clean)
      if kept.count == mostPerHost { break }
    }
    return kept
  }

  public static func canAdd(_ selector: String, to hidden: [String]) -> Bool {
    hidden.contains(selector) || hidden.count < mostPerHost
  }

  public static func restoring(_ selectors: [String], into hidden: [String]) -> [String] {
    sanitized(all: hidden + selectors)
  }
}

nonisolated public struct ElementZapLadder: Hashable, Sendable {
  public static let deepest = 12

  public private(set) var chain: [String]
  public private(set) var level = 0

  public init?(chain: [String]) {
    let cleaned = Array(ElementZapSelector.sanitized(all: chain).prefix(Self.deepest))
    guard !cleaned.isEmpty else { return nil }
    self.chain = cleaned
  }

  public init?(message body: Any?) {
    guard let fields = body as? [String: Any], fields["type"] as? String == "pick", let chain = fields["chain"] as? [String] else { return nil }
    self.init(chain: chain)
  }

  public var selector: String { chain[level] }
  public var canWiden: Bool { level < chain.count - 1 }
  public var canNarrow: Bool { level > 0 }

  @discardableResult
  public mutating func widen() -> Bool {
    guard canWiden else { return false }
    level += 1
    return true
  }

  @discardableResult
  public mutating func narrow() -> Bool {
    guard canNarrow else { return false }
    level -= 1
    return true
  }
}

nonisolated public struct ElementZapSession: Hashable, Sendable {
  public static let deepestUndo = 50

  public private(set) var ladder: ElementZapLadder?
  public private(set) var undoStack: [String] = []

  public init() {}

  public var selected: String? { ladder?.selector }
  public var canWiden: Bool { ladder?.canWiden ?? false }
  public var canNarrow: Bool { ladder?.canNarrow ?? false }
  public var canHide: Bool { ladder != nil }
  public var canUndo: Bool { !undoStack.isEmpty }

  public mutating func pick(_ ladder: ElementZapLadder?) -> String? {
    self.ladder = ladder
    return ladder?.selector
  }

  public mutating func widen() -> String? {
    guard ladder?.widen() == true else { return nil }
    return ladder?.selector
  }

  public mutating func narrow() -> String? {
    guard ladder?.narrow() == true else { return nil }
    return ladder?.selector
  }

  public mutating func hide() -> String? {
    guard let selector = ladder?.selector else { return nil }
    ladder = nil
    undoStack.removeAll { $0 == selector }
    undoStack.append(selector)
    if undoStack.count > Self.deepestUndo { undoStack.removeFirst(undoStack.count - Self.deepestUndo) }
    return selector
  }

  public mutating func undo() -> String? {
    ladder = nil
    return undoStack.popLast()
  }

  public mutating func forgetUndo() {
    undoStack.removeAll()
  }
}

@MainActor public protocol HiddenElementStore: AnyObject {
  func selectors(for host: String) async -> [String]?
  func hide(_ selector: String, on host: String) async -> Bool
  func unhide(_ selector: String, on host: String) async -> Bool
  func unhideAll(on host: String) async -> Bool
}

@MainActor public final class UnconnectedHiddenElementStore: HiddenElementStore {
  public init() {}
  public func selectors(for host: String) async -> [String]? { [] }
  public func hide(_ selector: String, on host: String) async -> Bool { false }
  public func unhide(_ selector: String, on host: String) async -> Bool { false }
  public func unhideAll(on host: String) async -> Bool { false }
}
