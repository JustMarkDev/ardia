import Foundation

@MainActor
final class TalkAudioSession {
  private let release: () -> Void
  private var isActive = false

  init(release: @escaping () -> Void) {
    self.release = release
  }

  func route(activate: () throws -> Void, onFailure: (any Error) -> Void) -> Bool {
    do {
      try activate()
      isActive = true
      return true
    } catch {
      onFailure(error)
      deactivate()
      return false
    }
  }

  func deactivate() {
    guard isActive else { return }
    isActive = false
    release()
  }
}

@MainActor
final class TalkReadings {
  private var newest = 0

  func cancel() {
    newest += 1
  }

  @discardableResult
  func start<Speaker>(
    load: @escaping @MainActor () async throws -> Speaker,
    setVoice: @escaping @MainActor (Speaker) async throws -> Void,
    settled: @escaping @MainActor () -> Void,
    play: @escaping @MainActor (Speaker) -> Void,
    failed: @escaping @MainActor () -> Void
  ) -> Task<Void, Never> {
    newest += 1
    let reading = newest
    return Task {
      do {
        let speaker = try await load()
        guard newest == reading else { return }
        try await setVoice(speaker)
        guard newest == reading else { return }
        settled()
        play(speaker)
      } catch {
        guard newest == reading else { return }
        settled()
        failed()
      }
    }
  }
}

@MainActor
final class TalkSpeakerLoad {
  var speaker: (any TalkVoice)?
  private var loading: Task<any TalkVoice, any Error>?

  var isLoading: Bool { loading != nil }

  func cancel() {
    loading?.cancel()
    loading = nil
    speaker = nil
  }

  func load<Input>(
    input: () throws -> Input,
    make: @escaping @MainActor (Input) async throws -> any TalkVoice,
    configure: @escaping @MainActor (any TalkVoice) -> Void
  ) async throws -> any TalkVoice {
    if let speaker { return speaker }
    if let loading { return try await loading.value }
    let input = try input()
    let task = Task {
      do {
        let made = try await make(input)
        try Task.checkCancellation()
        loading = nil
        configure(made)
        speaker = made
        return made
      } catch {
        if !Task.isCancelled { loading = nil }
        throw error
      }
    }
    loading = task
    return try await task.value
  }
}
