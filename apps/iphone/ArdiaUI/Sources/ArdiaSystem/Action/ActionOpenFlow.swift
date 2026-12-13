import Foundation

public enum ActionOpenFlow {
  public static func run(
    _ item: SharedItem,
    open: (URL) async -> Bool,
    outbox: any OutboxWriter,
    signal: () -> Void = OutboxSignal.post
  ) async -> OpenFallback? {
    guard let link = item.link, let request = ShareOutboxPlan.open(item) else { return .noWebPage }
    if let url = SystemLink.open(url: link.url).url(), await open(url) { return nil }
    do {
      try outbox.enqueue(request)
      signal()
      return .opensLater
    } catch .full {
      return .tooManyWaiting
    } catch {
      return .couldNotOpen
    }
  }
}
