#if canImport(WebKit)
import Foundation
import Synchronization
import WebKit

@MainActor
public final class ResearchPageLoader {
  static let searchTimeout: Duration = .seconds(10)
  static let pageTimeout: Duration = .seconds(8)
  static let inertRulesIdentifier = "ardia-research-inert"
  static let blockEverything = #"[{"trigger":{"url-filter":".*"},"action":{"type":"block"}}]"#

  nonisolated static let userAgent = "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1"

  private let fetcher: ResearchPageFetcher
  private let refusals: Refusals
  private var inertRules: WKContentRuleList?

  public var refusedPrivateAddress: Bool { refusals.happened }

  public func takeRefusedPrivateAddress() -> Bool { refusals.take() }

  public convenience init() {
    let refusals = Refusals()
    self.init(refusals: refusals, makeProxy: { ResearchProxy(onRefused: { refusals.record() }) })
  }

  convenience init(
    resolve: @escaping ResearchProxy.Resolve,
    route: @escaping ResearchProxy.Route,
    connectTimeout: TimeInterval = ResearchProxy.defaultConnectTimeout
  ) {
    let refusals = Refusals()
    self.init(refusals: refusals, makeProxy: {
      ResearchProxy(resolve: resolve, route: route, connectTimeout: connectTimeout, onRefused: { refusals.record() })
    })
  }

  private init(refusals: Refusals, makeProxy: @escaping @Sendable () -> ResearchProxy) {
    self.refusals = refusals
    fetcher = ResearchPageFetcher(makeProxy: makeProxy, onRefused: { refusals.record() })
  }

  isolated deinit {
    fetcher.stop()
  }

  public func finish() {
    fetcher.stop()
  }

  public func searchLinks(for query: String) async throws -> [ResearchLink] {
    guard let page = ResearchSearch.resultsPage(for: query) else { return [] }
    guard let fetched = try await fetcher.fetch(page, userAgent: Self.userAgent, languages: Self.languages, timeout: Self.searchTimeout, allowsHost: { _ in true }) else { return [] }
    return ResearchSearch.links(fromHTML: fetched.html)
  }

  public func read(_ link: ResearchLink) async -> ReadableContent? {
    do {
      guard let page = try await fetcher.fetch(link.url, userAgent: Self.userAgent, languages: Self.languages, timeout: Self.pageTimeout, allowsHost: { _ in true }) else { return nil }
      try Task.checkCancellation()
      return try await extract(page)
    } catch {
      return nil
    }
  }

  private static var languages: String { Locale.preferredLanguages.prefix(3).joined(separator: ",") }

  private func extract(_ page: ResearchPage) async throws -> ReadableContent? {
    let rules = try await inertRuleList()
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .nonPersistent()
    configuration.userContentController.add(rules)
    configuration.mediaTypesRequiringUserActionForPlayback = .all
    let webView = WKWebView(frame: CGRect(x: 0, y: 0, width: 390, height: 844), configuration: configuration)
    let waiter = InertPageWaiter()
    webView.navigationDelegate = waiter
    defer {
      webView.stopLoading()
      webView.navigationDelegate = nil
    }
    webView.loadHTMLString("<!doctype html><title></title>", baseURL: nil)
    guard try await waiter.wait(timeout: Self.pageTimeout) else { return nil }
    return try await ReadableContent.extract(html: page.html, url: page.url, in: webView)
  }

  private func inertRuleList() async throws -> WKContentRuleList {
    if let inertRules { return inertRules }
    guard let store = WKContentRuleListStore.default() else { throw ReadableContentError.pageNotLoaded }
    let compiled = try await store.compileContentRuleList(forIdentifier: Self.inertRulesIdentifier, encodedContentRuleList: Self.blockEverything)
    guard let compiled else { throw ReadableContentError.pageNotLoaded }
    inertRules = compiled
    return compiled
  }
}

nonisolated final class Refusals: Sendable {
  private let count = Atomic<Int>(0)

  var happened: Bool { count.load(ordering: .relaxed) > 0 }

  func record() {
    count.add(1, ordering: .relaxed)
  }

  func take() -> Bool {
    count.exchange(0, ordering: .relaxed) > 0
  }
}

@MainActor
private final class InertPageWaiter: NSObject, WKNavigationDelegate {
  private var continuation: CheckedContinuation<Bool, Never>?
  private var finished: Bool?

  func wait(timeout: Duration) async throws -> Bool {
    if let finished { return finished }
    let timer = Task { @MainActor [weak self] in
      try? await Task.sleep(for: timeout)
      self?.finish(false)
    }
    defer { timer.cancel() }
    return await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        if let finished {
          continuation.resume(returning: finished)
        } else {
          self.continuation = continuation
        }
      }
    } onCancel: {
      Task { @MainActor [weak self] in
        self?.finish(false)
      }
    }
  }

  private func finish(_ loaded: Bool) {
    guard finished == nil else { return }
    finished = loaded
    continuation?.resume(returning: loaded)
    continuation = nil
  }

  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    finish(true)
  }

  func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
    finish(false)
  }

  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error) {
    finish(false)
  }

  func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
    navigationAction.request.url?.scheme?.lowercased() == "about" ? .allow : .cancel
  }
}

#endif
