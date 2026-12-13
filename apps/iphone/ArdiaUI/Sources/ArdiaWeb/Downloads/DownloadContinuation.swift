#if canImport(BackgroundTasks) && os(iOS)
import ArdiaDesign
import ArdiaSystem
import BackgroundTasks
import Foundation
import UIKit

final class DownloadContinuation {
  static let identifierPrefix = AppIdentity.current.identifier("download.")

  private enum Hold {
    case requested(BGContinuedProcessingTaskRequest)
    case running(BGContinuedProcessingTask)
    case assertion(UIBackgroundTaskIdentifier)
  }

  private var holds: [UUID: Hold] = [:]
  private var latest: [UUID: DownloadCenter.Item] = [:]
  private var attempted: Set<UUID> = []

  static func identifier(for id: UUID) -> String {
    identifierPrefix + id.uuidString.lowercased()
  }

  @discardableResult
  func begin(_ item: DownloadCenter.Item) -> Bool {
    guard !attempted.contains(item.id) else { return isContinued(item.id) }
    attempted.insert(item.id)
    latest[item.id] = item
    let identifier = Self.identifier(for: item.id)
    let id = item.id
    let registered = BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: .main) { [weak self] task in
      MainActor.assumeIsolated { self?.started(task, for: id) }
    }
    let request = BGContinuedProcessingTaskRequest(identifier: identifier, title: Self.title(item), subtitle: Self.subtitle(item))
    request.strategy = .fail
    do {
      guard registered else { throw CocoaError(.featureUnsupported) }
      try BGTaskScheduler.shared.submit(request)
      holds[id] = .requested(request)
      return true
    } catch {
      holdAssertion(for: id)
      return false
    }
  }

  func isContinued(_ id: UUID) -> Bool {
    switch holds[id] {
    case .requested, .running: true
    case .assertion, nil: false
    }
  }

  func update(_ item: DownloadCenter.Item) {
    guard holds[item.id] != nil else { return }
    let previous = latest[item.id]
    latest[item.id] = item
    guard case .running(let task) = holds[item.id] else { return }
    Self.report(item, to: task, retitle: previous.map(Self.title) != Self.title(item))
  }

  func finish(_ item: DownloadCenter.Item) {
    latest[item.id] = nil
    guard let hold = holds.removeValue(forKey: item.id) else { return }
    switch hold {
    case .running(let task):
      Self.report(item, to: task, retitle: false)
      if case .finished = item.phase { task.progress.completedUnitCount = max(task.progress.totalUnitCount, task.progress.completedUnitCount) }
      task.setTaskCompleted(success: !item.phase.isFailure)
    case .requested(let request):
      BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: request.identifier)
    case .assertion(let token):
      UIApplication.shared.endBackgroundTask(token)
    }
  }

  private func started(_ task: BGTask, for id: UUID) {
    guard let task = task as? BGContinuedProcessingTask else {
      task.setTaskCompleted(success: false)
      return
    }
    guard case .requested = holds[id], let item = latest[id] else {
      task.setTaskCompleted(success: false)
      return
    }
    holds[id] = .running(task)
    task.expirationHandler = {
      Task { @MainActor in SystemLinkCenter.shared.cancelDownload(id) }
    }
    Self.report(item, to: task, retitle: true)
  }

  private func holdAssertion(for id: UUID) {
    let token = UIApplication.shared.beginBackgroundTask(withName: "ardia.download") { [weak self] in
      MainActor.assumeIsolated { self?.releaseAssertion(for: id) }
    }
    guard token != .invalid else { return }
    holds[id] = .assertion(token)
  }

  private func releaseAssertion(for id: UUID) {
    guard case .assertion(let token) = holds[id] else { return }
    holds[id] = nil
    UIApplication.shared.endBackgroundTask(token)
  }

  private static func report(_ item: DownloadCenter.Item, to task: BGContinuedProcessingTask, retitle: Bool) {
    if let expected = item.expected, expected > 0 {
      task.progress.totalUnitCount = expected
      task.progress.completedUnitCount = min(max(item.received, 0), expected)
    } else {
      task.progress.totalUnitCount = -1
      task.progress.completedUnitCount = max(item.received, 0)
    }
    if retitle { task.updateTitle(title(item), subtitle: subtitle(item)) }
  }

  static func title(_ item: DownloadCenter.Item) -> String {
    item.isPrivate || item.name == DownloadName.fallback ? String(localized: "Downloading") : item.name
  }

  static func subtitle(_ item: DownloadCenter.Item) -> String {
    item.isPrivate ? "" : item.site ?? ""
  }
}

extension DownloadCenter.Item.Phase {
  var isFailure: Bool {
    if case .failed = self { true } else { false }
  }
}
#endif
