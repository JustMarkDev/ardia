enum PageReveal {
  static func wait(
    forFrames: (@escaping @Sendable () -> Void) -> Void,
    start: ContinuousClock.Instant = .now,
    timeout: @escaping @MainActor (ContinuousClock.Instant) async -> Void = { try? await Task.sleep(until: $0, clock: .continuous) }
  ) async {
    let (signal, completion) = AsyncStream<Void>.makeStream()
    forFrames { completion.finish() }
    let deadline = Task {
      await timeout(start + .seconds(3))
      completion.finish()
    }
    defer { deadline.cancel() }
    for await _ in signal {}
  }
}
