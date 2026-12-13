import ArdiaDesign
import ArdiaSystem
import CoreSpotlight
import Foundation
import os

public enum SpotlightProbe {
  public static let argument = "-ArdiaSpotlightProbe"
  static let log = Logger(subsystem: AppIdentity.current.bundleRoot, category: "spotlight-probe")

  public static func run(after delay: Duration = .seconds(8)) {
    Task {
      try? await Task.sleep(for: delay)
      let tabs = SystemLinkCenter.shared.openTabs()
      let listed = tabs.map { "\($0.displayTitle)@\($0.lastActiveMs)" }.joined(separator: " | ")
      log.notice("probe tabs: \(listed, privacy: .public)")
      let suggested = (try? await TabEntityQuery().suggestedEntities().map(\.name).joined(separator: " | ")) ?? ""
      log.notice("probe suggested: \(suggested, privacy: .public)")
      let saved = SpotlightFingerprints.load(from: .standard)?.values.count ?? -1
      log.notice("probe fingerprints saved: \(saved, privacy: .public)")
      for text in ["title == \"*\"", "title == \"*swift*\"cd"] {
        let titles = await indexedTitles(matching: text, timeout: .seconds(8))
        if let titles {
          log.notice("probe spotlight [\(text, privacy: .public)] \(titles.count, privacy: .public): \(titles.sorted().joined(separator: " | "), privacy: .public)")
        } else {
          log.error("probe spotlight [\(text, privacy: .public)] timed out")
        }
      }
    }
  }

  static func indexedTitles(matching text: String, timeout: Duration) async -> [String]? {
    let found = OSAllocatedUnfairLock(initialState: [String]())
    let finished = OSAllocatedUnfairLock(initialState: false)
    let context = CSSearchQueryContext()
    context.fetchAttributes = ["title", "displayName"]
    let query = CSSearchQuery(queryString: text, queryContext: context)
    query.foundItemsHandler = { @Sendable items in
      let names = items.map { $0.attributeSet.title ?? $0.attributeSet.displayName ?? "" }
      found.withLock { $0.append(contentsOf: names) }
    }
    return await withCheckedContinuation { (continuation: CheckedContinuation<[String]?, Never>) in
      let resume: @Sendable ([String]?) -> Void = { value in
        let first = finished.withLock { done in
          defer { done = true }
          return !done
        }
        if first { continuation.resume(returning: value) }
      }
      query.completionHandler = { @Sendable error in
        resume(error == nil ? found.withLock { $0 } : nil)
      }
      query.start()
      Task {
        try? await Task.sleep(for: timeout)
        query.cancel()
        resume(nil)
      }
    }
  }
}
