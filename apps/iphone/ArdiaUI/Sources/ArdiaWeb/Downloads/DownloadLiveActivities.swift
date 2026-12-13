#if canImport(ActivityKit) && os(iOS)
import ActivityKit
import ArdiaSystem
import Foundation

final class DownloadLiveActivities: DownloadObserving {
  private var activities: [UUID: String] = [:]
  private var pacing: [UUID: DownloadActivityPacing] = [:]
  private let continuation = DownloadContinuation()
  private let now: () -> TimeInterval

  init(now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
    self.now = now
  }

  func downloadChanged(_ item: DownloadCenter.Item) {
    switch item.phase {
    case .running:
      if item.name != DownloadName.fallback || item.received > 0 { continuation.begin(item) }
      continuation.update(item)
      guard !item.isPrivate, !continuation.isContinued(item.id) else { return }
      progressed(item)
    case .finished:
      continuation.finish(item)
      end(item, state: .init(bytes: item.received, total: item.expected ?? item.received, phase: .done))
    case .failed(let reason):
      continuation.finish(item)
      end(item, state: .init(bytes: item.received, total: item.expected, phase: .failed, detail: reason == .cancelled ? nil : reason.detail))
    }
  }

  private func progressed(_ item: DownloadCenter.Item) {
    let state = DownloadActivityAttributes.ContentState(bytes: item.received, total: item.expected)
    if let activityID = activities[item.id] {
      var pace = pacing[item.id] ?? DownloadActivityPacing()
      guard pace.shouldUpdate(received: item.received, expected: item.expected, at: now()) else { return }
      pacing[item.id] = pace
      let content = ActivityContent(state: state, staleDate: .now.addingTimeInterval(DownloadActivityPacing.staleAfter))
      Task { await Self.find(activityID)?.update(content) }
      return
    }
    guard DownloadActivityPacing.wanted(expected: item.expected, received: item.received), ActivityAuthorizationInfo().areActivitiesEnabled else { return }
    let attributes = DownloadActivityAttributes(downloadID: item.id.uuidString, title: item.name, site: item.site)
    do {
      let content = ActivityContent(state: state, staleDate: .now.addingTimeInterval(DownloadActivityPacing.staleAfter))
      activities[item.id] = try Activity.request(attributes: attributes, content: content).id
      var pace = DownloadActivityPacing()
      _ = pace.shouldUpdate(received: item.received, expected: item.expected, at: now())
      pacing[item.id] = pace
    } catch {
      activities[item.id] = nil
    }
  }

  private func end(_ item: DownloadCenter.Item, state: DownloadActivityAttributes.ContentState) {
    pacing[item.id] = nil
    guard let activityID = activities.removeValue(forKey: item.id) else { return }
    let dismissal: ActivityUIDismissalPolicy = state.phase == .done ? .after(.now.addingTimeInterval(4)) : .after(.now.addingTimeInterval(8))
    Task { await Self.find(activityID)?.end(ActivityContent(state: state, staleDate: nil), dismissalPolicy: dismissal) }
  }

  private nonisolated static func find(_ id: String) -> Activity<DownloadActivityAttributes>? {
    Activity<DownloadActivityAttributes>.activities.first { $0.id == id }
  }
}
#endif
