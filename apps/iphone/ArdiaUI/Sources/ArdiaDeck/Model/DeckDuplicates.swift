import Foundation

nonisolated public enum DeckDuplicates {
  public struct Candidate: Hashable, Sendable {
    public var id: String
    public var url: String
    public var lastActiveMs: Int64
    public var held: Bool

    public init(id: String, url: String, lastActiveMs: Int64, held: Bool = false) {
      self.id = id
      self.url = url
      self.lastActiveMs = lastActiveMs
      self.held = held
    }
  }

  public static func samePageKey(_ url: String) -> String {
    let parts = url.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)
    let document = withoutTrailingPathSlash(parts[0])
    let fragment = parts.count > 1 ? withoutTrailingPathSlash(parts[1]) : ""
    return fragment.isEmpty ? document : "\(document)#\(fragment)"
  }

  static func withoutTrailingPathSlash(_ part: Substring) -> String {
    let end = part.firstIndex(of: "?") ?? part.endIndex
    let path = part[..<end]
    guard path.hasSuffix("/") else { return String(part) }
    return String(path.dropLast() + part[end...])
  }

  public static func ids(in candidates: [Candidate], selected: String?) -> [String] {
    var held: Set<String> = []
    var closable: [String: [Candidate]] = [:]
    for candidate in candidates where !candidate.url.isEmpty {
      let key = samePageKey(candidate.url)
      if candidate.held {
        held.insert(key)
      } else {
        closable[key, default: []].append(candidate)
      }
    }
    var closing: Set<String> = []
    for (key, tabs) in closable where tabs.count + (held.contains(key) ? 1 : 0) >= 2 {
      let kept = kept(in: tabs, held: held.contains(key), selected: selected)
      closing.formUnion(tabs.map(\.id).filter { $0 != kept })
    }
    return candidates.map(\.id).filter(closing.contains)
  }

  static func kept(in tabs: [Candidate], held: Bool, selected: String?) -> String? {
    if let selected, tabs.contains(where: { $0.id == selected }) { return selected }
    if held { return nil }
    var best: Candidate?
    for tab in tabs where best.map({ tab.lastActiveMs > $0.lastActiveMs }) ?? true { best = tab }
    return best?.id
  }
}
