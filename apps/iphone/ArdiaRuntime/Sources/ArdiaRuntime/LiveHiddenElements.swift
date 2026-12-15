import ArdiaCoreKit
import ArdiaWeb
import Foundation

public final class LiveHiddenElements: HiddenElementStore {
  private let runtime: CoreRuntime

  public init(runtime: CoreRuntime) {
    self.runtime = runtime
  }

  private func store() async -> HiddenElements? {
    await runtime.openedClient()?.core.hiddenElements()
  }

  public func selectors(for host: String) async -> [String]? {
    guard let store = await store(), let saved = try? await store.list(host: host) else { return nil }
    return saved.map(\.selector)
  }

  public func hide(_ selector: String, on host: String) async -> Bool {
    guard let store = await store() else { return false }
    return (try? await store.add(host: host, selector: selector)) != nil
  }

  public func unhide(_ selector: String, on host: String) async -> Bool {
    guard let store = await store() else { return false }
    return (try? await store.remove(host: host, selector: selector)) != nil
  }

  public func unhideAll(on host: String) async -> Bool {
    guard let store = await store() else { return false }
    return (try? await store.clearForHost(host: host)) != nil
  }
}
