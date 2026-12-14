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

  public static func samePageKey(_ url: String) -> Substring {
    var page = Substring(url)
    if let hash = url.firstIndex(of: "#") {
      let fragment = url[url.index(after: hash)...]
      if !fragment.hasPrefix("/"), !fragment.hasPrefix("!/") { page = url[..<hash] }
    }
    if page.hasSuffix("/") { page = page.dropLast() }
    return page
  }

  public static func ids(in candidates: [Candidate], selected: String?) -> [String] {
    var held: Set<Substring> = []
    var closable: [Substring: [Candidate]] = [:]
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
