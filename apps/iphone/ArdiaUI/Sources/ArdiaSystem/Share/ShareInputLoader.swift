import Foundation
import Synchronization
import UniformTypeIdentifiers

public nonisolated enum ShareInputLoader {
  public struct Request: @unchecked Sendable {
    public let providers: [NSItemProvider]
    public let contextTitle: String

    public init(providers: [NSItemProvider], contextTitle: String) {
      self.providers = Array(providers.prefix(ShareInput.providerLimit))
      self.contextTitle = String(contextTitle.prefix(ShareInput.titleReadLimit))
    }

    public init(items: [NSExtensionItem]) {
      let providers = items.lazy.flatMap { $0.attachments ?? [] }.prefix(ShareInput.providerLimit)
      let title = items.lazy.compactMap { $0.attributedContentText?.string ?? $0.attributedTitle?.string }.first ?? ""
      self.init(providers: Array(providers), contextTitle: title)
    }
  }

  @concurrent
  public static func read(_ request: Request, source: ExternalSource, gate: some ExternalLinkGate, deadline: Duration = ShareInput.deadline) async -> SharedItem {
    let loaded = await load(request.providers, deadline: deadline)
    return ShareInput.resolve(loaded, contextTitle: request.contextTitle, source: source, gate: gate)
  }

  static func load(_ providers: [NSItemProvider], deadline: Duration) async -> [ShareInput.Loaded] {
    guard !providers.isEmpty else { return [] }
    let gather = Gather(expected: providers.count)
    let timer = Task {
      try? await Task.sleep(for: deadline)
      gather.expire()
    }
    defer { timer.cancel() }
    return await withCheckedContinuation { continuation in
      gather.start(continuation)
      for (index, provider) in providers.enumerated() {
        loadOne(provider) { gather.put($0, at: index) }
      }
    }
  }

  static func loadOne(_ provider: NSItemProvider, done: @escaping @Sendable (ShareInput.Loaded?) -> Void) {
    if provider.hasItemConformingToTypeIdentifier(UTType.propertyList.identifier) {
      #if os(iOS)
        provider.loadItem(forTypeIdentifier: UTType.propertyList.identifier, options: nil) { item, _ in
          done(ShareInput.page(from: item))
        }
      #else
        _ = provider.loadDataRepresentation(forTypeIdentifier: UTType.propertyList.identifier) { data, _ in
          guard let data, data.count <= ShareInput.rawTextLimit else { return done(nil) }
          done(ShareInput.page(from: try? PropertyListSerialization.propertyList(from: data, format: nil)))
        }
      #endif
    } else if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
      _ = provider.loadObject(ofClass: URL.self) { url, _ in
        done(url.flatMap { $0.absoluteString.utf8.count <= LinkRules.longestLink ? .url($0.absoluteString) : nil })
      }
    } else if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
      _ = provider.loadObject(ofClass: String.self) { text, _ in done(text.flatMap(ShareInput.text(from:))) }
    } else {
      done(nil)
    }
  }

  final class Gather: Sendable {
    struct State {
      var slots: [ShareInput.Loaded?]
      var filled: [Bool]
      var remaining: Int
      var continuation: CheckedContinuation<[ShareInput.Loaded], Never>?
      var expired = false
    }

    private let state: Mutex<State>

    init(expected: Int) {
      state = Mutex(State(slots: Array(repeating: nil, count: expected), filled: Array(repeating: false, count: expected), remaining: expected))
    }

    func start(_ continuation: CheckedContinuation<[ShareInput.Loaded], Never>) {
      let resumeNow: [ShareInput.Loaded]? = state.withLock { state in
        if state.expired || state.remaining == 0 { return state.slots.compactMap(\.self) }
        state.continuation = continuation
        return nil
      }
      if let resumeNow { continuation.resume(returning: resumeNow) }
    }

    func put(_ loaded: ShareInput.Loaded?, at index: Int) {
      let finished: (CheckedContinuation<[ShareInput.Loaded], Never>, [ShareInput.Loaded])? = state.withLock { state in
        guard !state.expired, state.slots.indices.contains(index), !state.filled[index] else { return nil }
        state.filled[index] = true
        state.slots[index] = loaded
        state.remaining -= 1
        guard state.remaining == 0, let continuation = state.continuation else { return nil }
        state.continuation = nil
        return (continuation, state.slots.compactMap(\.self))
      }
      if let finished { finished.0.resume(returning: finished.1) }
    }

    func expire() {
      let finished: (CheckedContinuation<[ShareInput.Loaded], Never>, [ShareInput.Loaded])? = state.withLock { state in
        state.expired = true
        guard let continuation = state.continuation else { return nil }
        state.continuation = nil
        return (continuation, state.slots.compactMap(\.self))
      }
      if let finished { finished.0.resume(returning: finished.1) }
    }
  }
}
