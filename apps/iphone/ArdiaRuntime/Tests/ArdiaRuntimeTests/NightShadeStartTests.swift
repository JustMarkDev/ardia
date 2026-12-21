import ArdiaShell
import Foundation
import Testing
import WebKit
@testable import ArdiaRuntime

@Suite("Night Shade starts from the site's own state", .serialized, .timeLimit(.minutes(2)))
struct NightShadeStartTests {
  let defaults: UserDefaults
  let suite = "ardia.tests.shadestart.\(UUID().uuidString)"
  let sites: SiteStore

  init() throws {
    defaults = try #require(UserDefaults(suiteName: suite))
    sites = SiteStore(defaults: defaults)
  }

  func controller(global: SiteNightShade = .always, webView: WKWebView) -> NightShadeController {
    NightShadeController(sites: sites, globalMode: { global }, webViews: { [(webView, false)] }, defaults: defaults)
  }

  func webView() -> WKWebView {
    WKWebView(frame: CGRect(x: 0, y: 0, width: 400, height: 800), configuration: WKWebViewConfiguration())
  }

  func nightShadeScripts(in webView: WKWebView) -> [WKUserScript] {
    webView.configuration.userContentController.userScripts.filter { $0.source.contains(NightShadeScript.marker) }
  }

  static func page(background: String, nonce: String) -> String {
    """
    <!doctype html><html><head>
    <script>window.__headSaw = !!document.getElementById("ardia-night-shade")</script>
    <style>body{background:\(background);color:#888}</style></head>
    <body><script>window.__bodySaw = !!document.getElementById("ardia-night-shade")</script>
    <p>Article text</p><script>window.__nonce = "\(nonce)"</script></body></html>
    """
  }

  func load(background: String, host: String, nonce: String, into webView: WKWebView) async throws {
    webView.loadHTMLString(Self.page(background: background, nonce: nonce), baseURL: URL(string: "https://\(host)/"))
    let ready = "window.__nonce === \"\(nonce)\" && document.readyState === \"complete\""
    let deadline = Date.now.addingTimeInterval(20)
    while Date.now < deadline {
      if (try? await webView.evaluateJavaScript(ready)) as? Bool == true { return }
      try await Task.sleep(for: .milliseconds(25))
    }
    Issue.record("timed out waiting for page \(nonce) on \(host)")
    throw CancellationError()
  }

  func flag(_ name: String, in webView: WKWebView) async throws -> Bool? {
    try await webView.evaluateJavaScript("window.\(name)") as? Bool
  }

  func isShaded(_ webView: WKWebView) async throws -> Bool? {
    try await webView.evaluateJavaScript("!!document.getElementById(\"ardia-night-shade\")") as? Bool
  }

  @Test("The start state is the site's mode and what is known of its tone, keyed by the normalized host")
  func startStateFollowsTheSite() {
    let view = webView()
    let shade = controller(global: .automatic, webView: view)
    #expect(shade.startState(for: "WWW.Light.example", isPrivate: false) == NightShadeStart(host: "light.example", mode: .automatic, knownDark: false))
    shade.setSite(true, host: "light.example", isPrivate: false)
    shade.recordTone(host: "light.example", isPrivate: false, dark: true)
    #expect(shade.startState(for: "light.example", isPrivate: false) == NightShadeStart(host: "light.example", mode: .always, knownDark: true))
    #expect(shade.startState(for: "light.example", isPrivate: true).mode == .always)
    #expect(shade.startState(for: nil, isPrivate: false) == NightShadeStart(host: "", mode: .disabled, knownDark: false))
    #expect(shade.startState(for: "", isPrivate: false) == NightShadeStart(host: "", mode: .disabled, knownDark: false))
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("The script carries the start state and asks native when it has none")
  func scriptCarriesTheStart() {
    let start = NightShadeStart(host: "a.example", mode: .always, knownDark: true)
    #expect(NightShadeScript.source(start).contains(#"{"host":"a.example","knownDark":true,"mode":"always"}"#))
    #expect(!NightShadeScript.source(start).contains(NightShadeScript.startPlaceholder))
    #expect(!NightShadeScript.source(nil).contains(NightShadeScript.startPlaceholder))
    #expect(NightShadeScript.source(start) == NightShadeScript.source(start))
  }

  @Test("Baking swaps only Night Shade's own script and skips a state it already holds")
  func bakingKeepsOtherScripts() {
    let view = webView()
    let shade = controller(webView: view)
    let other = WKUserScript(source: "window.__other = true", injectionTime: .atDocumentEnd, forMainFrameOnly: true)
    view.configuration.userContentController.addUserScript(other)
    shade.prepare(view, host: "a.example", isPrivate: false)
    shade.prepare(view, host: "a.example", isPrivate: false)
    #expect(view.configuration.userContentController.userScripts.count == 2)
    #expect(view.configuration.userContentController.userScripts.first?.source == "window.__other = true")
    #expect(nightShadeScripts(in: view).map(\.source) == [NightShadeScript.source(shade.startState(for: "a.example", isPrivate: false))])
    shade.prepare(view, host: "b.example", isPrivate: false)
    #expect(view.configuration.userContentController.userScripts.count == 2)
    #expect(view.configuration.userContentController.userScripts.first?.source == "window.__other = true")
    #expect(nightShadeScripts(in: view).map(\.source) == [NightShadeScript.source(shade.startState(for: "b.example", isPrivate: false))])
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("A light site is shaded before its first script runs, without waiting for a reply from the app")
  func aLightSiteIsShadedBeforeItsFirstScript() async throws {
    let view = webView()
    let shade = controller(webView: view)
    shade.prepare(view, host: "light.example", isPrivate: false)
    try await load(background: "#fff", host: "light.example", nonce: "1", into: view)
    #expect(try await flag("__headSaw", in: view) == true)
    #expect(try await flag("__bodySaw", in: view) == true)
    #expect(try await isShaded(view) == true)
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("A site known to have its own dark look is left alone")
  func aKnownDarkSiteIsLeftAlone() async throws {
    let view = webView()
    let shade = controller(webView: view)
    shade.recordTone(host: "dark.example", isPrivate: false, dark: true)
    shade.prepare(view, host: "dark.example", isPrivate: false)
    try await load(background: "#111", host: "dark.example", nonce: "1", into: view)
    #expect(try await flag("__headSaw", in: view) == false)
    #expect(try await isShaded(view) == false)
    defaults.removePersistentDomain(forName: suite)
  }

  @Test("Each navigation is baked for its own host before the page loads")
  func eachNavigationIsBakedForItsHost() async throws {
    let view = webView()
    let shade = controller(webView: view)
    shade.setSite(false, host: "off.example", isPrivate: false)
    shade.prepare(view, host: "light.example", isPrivate: false)
    try await load(background: "#fff", host: "light.example", nonce: "light", into: view)
    #expect(try await flag("__headSaw", in: view) == true)

    shade.prepare(view, host: "off.example", isPrivate: false)
    try await load(background: "#fff", host: "off.example", nonce: "off", into: view)
    #expect(try await flag("__headSaw", in: view) == false)
    #expect(try await isShaded(view) == false)

    shade.prepare(view, host: "light.example", isPrivate: false)
    try await load(background: "#fff", host: "light.example", nonce: "again", into: view)
    #expect(try await flag("__headSaw", in: view) == true)
    #expect(nightShadeScripts(in: view).count == 1)
    defaults.removePersistentDomain(forName: suite)
  }
}
