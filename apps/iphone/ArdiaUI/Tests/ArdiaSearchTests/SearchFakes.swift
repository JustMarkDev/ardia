import ArdiaSearch
import ArdiaShell
import Foundation
import Synchronization

nonisolated final class ManualSleeper: Sendable {
  private let waiting = Mutex<[UUID: CheckedContinuation<Void, any Error>]>([:])
  private let requested = Mutex<[Duration]>([])

  var pending: Int { waiting.withLock { $0.count } }
  var durations: [Duration] { requested.withLock { $0 } }

  func sleep(_ duration: Duration) async throws {
    requested.withLock { $0.append(duration) }
    let id = UUID()
    try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
        waiting.withLock { $0[id] = continuation }
        if Task.isCancelled, let stored = waiting.withLock({ $0.removeValue(forKey: id) }) {
          stored.resume(throwing: CancellationError())
        }
      }
    } onCancel: {
      waiting.withLock { $0.removeValue(forKey: id) }?.resume(throwing: CancellationError())
    }
  }

  func advance() {
    let all = waiting.withLock { state in
      defer { state.removeAll() }
      return Array(state.values)
    }
    for continuation in all { continuation.resume() }
  }
}

nonisolated final class FakeOmnibox: OmniboxServices {
  struct Call: Sendable {
    var query: String
    var options: OmniboxSuggestOptions
  }

  private struct State {
    var calls: [Call] = []
    var warmCalls: [Call] = []
    var cancelled: [String] = []
    var forgotten: [String] = []
    var answered: [Int] = []
    var held: Set<String> = []
    var releases: [String: CheckedContinuation<Void, Never>] = [:]
  }

  private let state = Mutex(State())
  let remoteSuggestionsEnabled: Bool
  let idleValue: OmniboxIdle
  let completionFor: @Sendable (String) -> String
  let ignoresCancellation: Bool
  let warm: Bool
  let keywordScopes: [String: OmniboxScope]
  let offeredScopes: [String: OmniboxScope]

  init(
    remote: Bool = true, idle: OmniboxIdle = .empty, ignoresCancellation: Bool = false, warm: Bool = false,
    keywordScopes: [String: OmniboxScope] = [:], offeredScopes: [String: OmniboxScope] = [:],
    completion: @escaping @Sendable (String) -> String = { _ in "" }
  ) {
    remoteSuggestionsEnabled = remote
    idleValue = idle
    self.ignoresCancellation = ignoresCancellation
    self.warm = warm
    self.keywordScopes = keywordScopes
    self.offeredScopes = offeredScopes
    completionFor = completion
  }

  var calls: [Call] { state.withLock { $0.calls } }
  var warmCalls: [Call] { state.withLock { $0.warmCalls } }
  var cancelled: [String] { state.withLock { $0.cancelled } }
  var forgotten: [String] { state.withLock { $0.forgotten } }
  var answered: [Int] { state.withLock { $0.answered } }

  func hold(_ query: String) { state.withLock { _ = $0.held.insert(query) } }

  func release(_ query: String) {
    let continuation = state.withLock { state in
      state.held.remove(query)
      return state.releases.removeValue(forKey: query)
    }
    continuation?.resume()
  }

  func classify(_ text: String) -> OmniboxInput {
    let trimmed = text.trimmingCharacters(in: .whitespaces)
    if trimmed.contains(":") || (trimmed.contains(".") && !trimmed.contains(" ")) {
      return .url(trimmed.contains("://") || trimmed.contains(":") ? trimmed : "https://" + trimmed)
    }
    return .search(trimmed)
  }

  func resolve(_ text: String) -> String {
    switch classify(text) {
    case .url(let url): url
    case .search(let query): "https://search.example/?q=" + (query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
    }
  }

  func currentEngine() -> OmniboxEngine { OmniboxEngine(id: "example", name: "Example") }

  func remoteRequest(_ query: String) -> String? {
    "https://suggest.example/?q=" + (query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
  }

  func remoteAnswered(_ request: String, status: Int) { state.withLock { $0.answered.append(status) } }

  func parseRemote(_ body: Data) -> OmniboxRemote {
    let words = String(decoding: body, as: UTF8.self).split(separator: ",").map(String.init)
    return OmniboxRemote(queries: words)
  }

  func suggest(_ query: String, options: OmniboxSuggestOptions) async throws(CoreError) -> OmniboxResult {
    state.withLock { $0.calls.append(Call(query: query, options: options)) }
    if state.withLock({ $0.held.contains(query) }) {
      await withTaskCancellationHandler {
        await withCheckedContinuation { continuation in
          state.withLock { $0.releases[query] = continuation }
        }
      } onCancel: {
        let continuation = state.withLock { state in
          state.cancelled.append(query)
          return ignoresCancellation ? nil : state.releases.removeValue(forKey: query)
        }
        continuation?.resume()
      }
      if Task.isCancelled, !ignoresCancellation { throw .cancelled }
    }
    return result(for: query, options: options)
  }

  func suggestWarm(_ query: String, options: OmniboxSuggestOptions) -> OmniboxResult? {
    state.withLock { $0.warmCalls.append(Call(query: query, options: options)) }
    return warm ? result(for: query, options: options) : nil
  }

  private func result(for query: String, options: OmniboxSuggestOptions) -> OmniboxResult {
    var items: [OmniboxSuggestion] = [
      .search(key: "search:" + query, query: query, url: resolve(query), engine: "Example", suggested: false, bang: false),
    ]
    items += options.remote.queries.map {
      .search(key: "search:" + $0, query: $0, url: resolve($0), engine: "Example", suggested: true, bang: false)
    }
    return OmniboxResult(items: items, completion: options.preventInline ? "" : completionFor(query))
  }

  func idle(limit: Int) async -> OmniboxIdle { idleValue }

  func forgetSearch(_ query: String) async throws(CoreError) {
    state.withLock { $0.forgotten.append(query) }
  }

  func keywordScope(_ text: String) -> OmniboxScope? {
    keywordScopes[text.trimmingCharacters(in: .whitespaces).lowercased()]
  }

  func offeredScope(typed: String, completion: String) -> OmniboxScope? {
    let trimmed = typed.trimmingCharacters(in: .whitespaces)
    guard !trimmed.isEmpty, !trimmed.contains(" ") else { return nil }
    return offeredScopes[(typed + completion).lowercased()] ?? offeredScopes[trimmed.lowercased()]
  }

  func scopedSearchURL(_ scope: OmniboxScope, query: String) -> String? {
    guard scope.url.contains("%s") else { return nil }
    return scope.url.replacingOccurrences(of: "%s", with: query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
  }
}

nonisolated final class FakeFetcher: SuggestionFetching {
  private let state = Mutex<[(URL, Int)]>([])
  let body: Data
  let status: Int

  init(body: Data = Data("alpha,beta".utf8), status: Int = 200) {
    self.body = body
    self.status = status
  }

  var requests: [(URL, Int)] { state.withLock { $0 } }

  func fetch(_ url: URL, limit: Int, timeout: Duration) async throws -> Data {
    state.withLock { $0.append((url, limit)) }
    guard status == 200 else { throw SuggestionFetchError.badStatus(status) }
    guard body.count <= limit else { throw SuggestionFetchError.tooLarge }
    return body
  }
}

@MainActor final class FakePasteboard: PasteboardReading {
  let offer: PasteOffer?
  let content: String?
  private(set) var reads = 0
  private(set) var detections = 0

  init(offer: PasteOffer?, content: String?) {
    self.offer = offer
    self.content = content
  }

  func detect() async -> PasteOffer? {
    detections += 1
    return offer
  }

  func read() -> String? {
    reads += 1
    return content
  }
}

func settle(until condition: () -> Bool) async {
  for _ in 0..<2000 {
    if condition() { return }
    await Task.yield()
  }
}
