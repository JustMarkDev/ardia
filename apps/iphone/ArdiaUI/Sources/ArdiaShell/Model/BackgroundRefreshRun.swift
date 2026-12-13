import Foundation
import Synchronization

public nonisolated final class BackgroundRefreshRun: Sendable {
  private struct State {
    var completed = false
    var task: Task<Void, Never>?
  }

  private let state = Mutex(State())
  private let cancelWork: @Sendable () -> Void
  private let complete: @Sendable (Bool) -> Void

  private init(cancel: @escaping @Sendable () -> Void, complete: @escaping @Sendable (Bool) -> Void) {
    cancelWork = cancel
    self.complete = complete
  }

  @discardableResult
  public static func start(
    work: @escaping @Sendable () async -> Bool,
    flush: @escaping @Sendable () async -> Void,
    cancel: @escaping @Sendable () -> Void,
    complete: @escaping @Sendable (Bool) -> Void
  ) -> BackgroundRefreshRun {
    let run = BackgroundRefreshRun(cancel: cancel, complete: complete)
    let task = Task {
      let succeeded = await work()
      guard !Task.isCancelled else { return }
      await flush()
      run.finish(success: succeeded && !Task.isCancelled)
    }
    let alreadyExpired = run.state.withLock { state in
      state.task = task
      return state.completed
    }
    if alreadyExpired { task.cancel() }
    return run
  }

  public var isCompleted: Bool { state.withLock { $0.completed } }

  public func expire() {
    let (task, first) = state.withLock { state in
      defer { state.completed = true }
      return (state.task, !state.completed)
    }
    task?.cancel()
    guard first else { return }
    cancelWork()
    complete(false)
  }

  private func finish(success: Bool) {
    let first = state.withLock { state in
      defer { state.completed = true }
      return !state.completed
    }
    if first { complete(success) }
  }
}
