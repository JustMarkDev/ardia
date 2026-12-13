import Synchronization

nonisolated final class DeckDemoFiles: Sendable {
  private let names = Mutex<[String: String]>([:])

  func assign(_ id: String, _ name: String) {
    names.withLock { $0[id] = name }
  }

  func name(for id: String) -> String? {
    names.withLock { $0[id] }
  }
}
