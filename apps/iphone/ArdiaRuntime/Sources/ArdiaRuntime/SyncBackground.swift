import ArdiaShell
import BackgroundTasks
import Foundation
import UIKit
import UniformTypeIdentifiers

public enum SyncBackground {
  static weak var coordinator: SyncCoordinator?
  static let budget = Duration.seconds(25)

  public static func register() {
    BGTaskScheduler.shared.register(forTaskWithIdentifier: SyncCoordinator.refreshTaskIdentifier, using: .main) { task in
      MainActor.assumeIsolated { run(task) }
    }
  }

  public static func schedule(after delay: TimeInterval = 15 * 60) {
    let request = BGAppRefreshTaskRequest(identifier: SyncCoordinator.refreshTaskIdentifier)
    request.earliestBeginDate = Date(timeIntervalSinceNow: delay)
    try? BGTaskScheduler.shared.submit(request)
  }

  private static func run(_ task: BGTask) {
    schedule()
    guard let coordinator else {
      task.setTaskCompleted(success: false)
      return
    }
    let runtime = coordinator.runtime
    let completion = RefreshCompletion(task)
    let refresh = BackgroundRefreshRun.start(
      work: { await coordinator.backgroundRefresh(deadline: budget) },
      flush: { try? await runtime.checkpoint() },
      cancel: { Task { @MainActor in coordinator.cancelCycle() } },
      complete: { success in Task { @MainActor in completion.finish(success: success) } }
    )
    task.expirationHandler = { refresh.expire() }
  }
}

final class RefreshCompletion {
  private let task: BGTask

  init(_ task: BGTask) {
    self.task = task
  }

  func finish(success: Bool) {
    task.setTaskCompleted(success: success)
  }
}

final class FolderPickerDelegate: NSObject, UIDocumentPickerDelegate {
  private let completion: (URL?) -> Void
  private var retained: FolderPickerDelegate?

  init(completion: @escaping (URL?) -> Void) {
    self.completion = completion
    super.init()
    retained = self
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    completion(urls.first)
    retained = nil
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    completion(nil)
    retained = nil
  }
}

public enum FolderPicker {
  public static func choose() async -> URL? {
    guard let presenter = topController() else { return nil }
    return await withCheckedContinuation { continuation in
      let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder], asCopy: false)
      picker.allowsMultipleSelection = false
      picker.shouldShowFileExtensions = false
      let delegate = FolderPickerDelegate { url in continuation.resume(returning: url) }
      picker.delegate = delegate
      presenter.present(picker, animated: true)
    }
  }

  static func topController() -> UIViewController? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let window = scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first?.windows.first
    var top = window?.rootViewController
    while let presented = top?.presentedViewController { top = presented }
    return top
  }
}
