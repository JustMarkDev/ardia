import Foundation

nonisolated public struct ReadingListEdit: Hashable, Sendable {
  public let key: String
  public let id: Int
  public let wasSaved: Bool
}

nonisolated public struct ReadingListMembership: Hashable, Sendable {
  public private(set) var isLoaded = false
  public private(set) var edits = 0
  private var confirmed: Set<String> = []
  private var shown: Set<String> = []
  private var latestEdit: [String: Int] = [:]

  public init() {}

  public func offer(for key: String) -> PageMenuReadingList {
    isLoaded ? .offered(isSaved: shown.contains(key)) : .notOffered
  }

  public func isSaved(_ key: String) -> Bool {
    shown.contains(key)
  }

  public mutating func load(_ saved: Set<String>, ifUnchangedSince edits: Int) {
    guard self.edits == edits, latestEdit.isEmpty else { return }
    confirmed = saved
    shown = saved
    isLoaded = true
  }

  public mutating func toggle(_ key: String) -> ReadingListEdit? {
    guard isLoaded else { return nil }
    edits += 1
    let wasSaved = shown.contains(key)
    if wasSaved { shown.remove(key) } else { shown.insert(key) }
    latestEdit[key] = edits
    return ReadingListEdit(key: key, id: edits, wasSaved: wasSaved)
  }

  public mutating func settle(_ edit: ReadingListEdit, succeeded: Bool) {
    if succeeded {
      if edit.wasSaved { confirmed.remove(edit.key) } else { confirmed.insert(edit.key) }
    }
    guard latestEdit[edit.key] == edit.id else { return }
    latestEdit[edit.key] = nil
    if confirmed.contains(edit.key) { shown.insert(edit.key) } else { shown.remove(edit.key) }
  }
}
