import ArdiaCoreKit
import ArdiaShell
import ArdiaWeb
import Foundation
import Observation
import UIKit
import WebKit

nonisolated struct NightShadeStart: Codable, Equatable, Sendable {
  let host: String
  let mode: SiteNightShade
  let knownDark: Bool
}

nonisolated enum NightShadeScript {
  static let worldName = "ArdiaNightShade"
  static let handler = "ardiaNightShade"
  static let marker = "__ardiaNightShade"
  static let startPlaceholder = "__ARDIA_NIGHT_SHADE_START__"

  static func apply(_ mode: SiteNightShade) -> String {
    "window.\(marker) && window.\(marker)(\"\(mode.rawValue)\")"
  }

  static func source(_ start: NightShadeStart?) -> String {
    template.replacingOccurrences(of: startPlaceholder, with: encoded(start))
  }

  static func encoded(_ start: NightShadeStart?) -> String {
    guard let start else { return "null" }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
    guard let data = try? encoder.encode(start) else { return "null" }
    return String(decoding: data, as: UTF8.self)
  }

  static let template = #"""
  (() => {
    if (window.__ardiaNightShade) return;
    const STYLE_ID = "ardia-night-shade";
    const CSS = "html{filter:invert(0.87) hue-rotate(180deg) contrast(0.92)!important;background-color:#fff!important}" +
      "img,video,canvas,picture,iframe,embed,object,svg image,:not(html)[style*=\"background-image\"]{filter:invert(1) hue-rotate(180deg)!important}" +
      "picture img{filter:none!important}";
    const start = __ARDIA_NIGHT_SHADE_START__;
    const host = location.hostname.toLowerCase().replace(/\.$/, "").replace(/^(www\.)+/, "");
    let mode = "disabled";
    let knownDark = false;
    const prefersDark = window.matchMedia("(prefers-color-scheme: dark)");
    const report = (active, dark) => {
      try {
        window.webkit.messageHandlers.ardiaNightShade.postMessage({ type: "nightShadeState", active, dark });
      } catch (e) {}
    };
    const luminance = (color) => {
      const m = /rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?/.exec(color || "");
      if (!m) return null;
      if (m[4] !== undefined && Number(m[4]) < 0.1) return null;
      const [r, g, b] = [m[1], m[2], m[3]].map((v) => {
        const c = Number(v) / 255;
        return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
      });
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const pageIsLight = () => {
      const root = document.documentElement;
      if (!root) return false;
      const scheme = getComputedStyle(root).colorScheme || "";
      if (/dark/.test(scheme) && (!/light/.test(scheme) || prefersDark.matches)) return false;
      for (const el of [document.body, root]) {
        if (!el) continue;
        const value = luminance(getComputedStyle(el).backgroundColor);
        if (value !== null) return value > 0.45;
      }
      return true;
    };
    const setStyle = (on) => {
      let style = document.getElementById(STYLE_ID);
      if (on && !style) {
        const parent = document.head || document.documentElement;
        if (!parent) return;
        style = document.createElement("style");
        style.id = STYLE_ID;
        style.textContent = CSS;
        parent.appendChild(style);
      } else if (!on && style) {
        style.remove();
      }
    };
    const wanted = () => mode === "always" || (mode === "automatic" && prefersDark.matches);
    const settle = () => {
      if (!wanted()) {
        setStyle(false);
        report(false, null);
        return;
      }
      setStyle(false);
      const light = pageIsLight();
      knownDark = !light;
      setStyle(light);
      report(light, !light);
    };
    window.__ardiaNightShade = (next) => {
      if (next === "disabled" || next === "automatic" || next === "always") mode = next;
      settle();
    };
    prefersDark.addEventListener("change", settle);
    const whenReady = () => {
      if (document.readyState === "loading") {
        if (wanted() && !knownDark) {
          setStyle(true);
          report(true, null);
        }
        document.addEventListener("DOMContentLoaded", settle, { once: true });
        window.addEventListener("load", settle, { once: true });
      } else {
        settle();
      }
    };
    if (start && start.host === host) {
      if (start.mode === "automatic" || start.mode === "always") mode = start.mode;
      knownDark = start.knownDark === true;
      whenReady();
    } else {
      (async () => {
        try {
          const answer = await window.webkit.messageHandlers.ardiaNightShade.postMessage({ type: "nightShade" });
          if (typeof answer === "string") {
            if (answer === "automatic" || answer === "always") mode = answer;
          } else if (answer && typeof answer === "object") {
            if (answer.mode === "automatic" || answer.mode === "always") mode = answer.mode;
            knownDark = answer.knownDark === true;
          }
        } catch (e) {}
        whenReady();
      })();
    }
  })();
  """#
}

final class NightShadeReplies: NSObject, WKScriptMessageHandlerWithReply {
  private let isPrivate: Bool
  private let resolve: (String, Bool) -> (mode: SiteNightShade, knownDark: Bool)
  private let report: (WKWebView?, String, Bool, Bool, Bool?) -> Void

  init(
    isPrivate: Bool,
    resolve: @escaping (String, Bool) -> (mode: SiteNightShade, knownDark: Bool),
    report: @escaping (WKWebView?, String, Bool, Bool, Bool?) -> Void
  ) {
    self.isPrivate = isPrivate
    self.resolve = resolve
    self.report = report
  }

  func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) async -> (Any?, String?) {
    guard message.frameInfo.isMainFrame,
      let host = message.webView?.url?.host() ?? message.frameInfo.request.url?.host(),
      !host.isEmpty
    else {
      return (["mode": SiteNightShade.disabled.rawValue, "knownDark": false], nil)
    }
    if let body = message.body as? [String: Any], body["type"] as? String == "nightShadeState" {
      let active = body["active"] as? Bool ?? false
      let dark = body["dark"] as? Bool
      report(message.webView, host, isPrivate, active, dark)
      return (true, nil)
    }
    let resolved = resolve(host, isPrivate)
    return (["mode": resolved.mode.rawValue, "knownDark": resolved.knownDark], nil)
  }
}

@Observable
public final class NightShadeController {
  static let darkHostsKey = "ardia.nightShade.darkHosts"
  static let darkHostsLimit = 256
  static let surfaceColor = UIColor(red: 0x29 / 255.0, green: 0x29 / 255.0, blue: 0x29 / 255.0, alpha: 1)

  @ObservationIgnored private let sites: SiteStore
  @ObservationIgnored private let globalMode: () -> SiteNightShade
  @ObservationIgnored private let webViews: () -> [(webView: WKWebView, isPrivate: Bool)]
  @ObservationIgnored private let onActiveChanged: (WKWebView, Bool) -> Void
  @ObservationIgnored private let defaults: UserDefaults
  @ObservationIgnored private var installed = NSHashTable<WKUserContentController>.weakObjects()
  @ObservationIgnored private var darkHosts: [String: Bool]
  @ObservationIgnored private var privateDarkHosts: [String: Bool] = [:]

  public init(
    sites: SiteStore,
    globalMode: @escaping () -> SiteNightShade,
    webViews: @escaping () -> [(webView: WKWebView, isPrivate: Bool)],
    defaults: UserDefaults = .standard,
    onActiveChanged: @escaping (WKWebView, Bool) -> Void = { _, _ in }
  ) {
    self.sites = sites
    self.globalMode = globalMode
    self.webViews = webViews
    self.defaults = defaults
    self.onActiveChanged = onActiveChanged
    darkHosts = defaults.dictionary(forKey: Self.darkHostsKey) as? [String: Bool] ?? [:]
  }

  public static func live(sites: SiteStore, runtime: CoreRuntime, web: WebSession, model: AppModel) -> NightShadeController {
    NightShadeController(
      sites: sites,
      globalMode: { SettingsBridge.nightShade(runtime.client?.settings.get(key: .nightShade) ?? .unset) },
      webViews: { [weak web, weak model] in
        guard let web, let model else { return [] }
        return model.tabs.tabs.compactMap { tab in web.existingTab(tab.id)?.webView.map { ($0, tab.isPrivate) } }
      },
      onActiveChanged: { [weak web, weak model] webView, active in
        webView.underPageBackgroundColor = active ? NightShadeController.surfaceColor : nil
        webView.backgroundColor = active ? NightShadeController.surfaceColor : .systemBackground
        guard let web, let model else { return }
        for tab in model.tabs.tabs {
          if let live = web.existingTab(tab.id), live.webView === webView {
            if live.state.isNightShadeActive != active { live.state.isNightShadeActive = active }
            return
          }
        }
      }
    )
  }

  public func mode(for host: String, isPrivate: Bool) -> SiteNightShade {
    sites.nightShade(for: host, isPrivate: isPrivate, default: globalMode())
  }

  public func isOn(for host: String, isPrivate: Bool, dark: Bool) -> Bool {
    switch mode(for: host, isPrivate: isPrivate) {
    case .always: true
    case .automatic: dark
    case .disabled: false
    }
  }

  public func knownDark(for host: String, isPrivate: Bool) -> Bool {
    let key = SiteStore.normalize(host)
    if isPrivate, let value = privateDarkHosts[key] { return value }
    return darkHosts[key] == true
  }

  func recordTone(host: String, isPrivate: Bool, dark: Bool) {
    let key = SiteStore.normalize(host)
    guard !key.isEmpty else { return }
    if isPrivate {
      if privateDarkHosts.count >= Self.darkHostsLimit, privateDarkHosts[key] == nil {
        privateDarkHosts.removeAll()
      }
      privateDarkHosts[key] = dark
      return
    }
    guard darkHosts[key] != dark else { return }
    if darkHosts.count >= Self.darkHostsLimit, darkHosts[key] == nil {
      darkHosts.removeAll()
    }
    darkHosts[key] = dark
    defaults.set(darkHosts, forKey: Self.darkHostsKey)
  }

  public func forgetTones() {
    darkHosts.removeAll()
    privateDarkHosts.removeAll()
    defaults.removeObject(forKey: Self.darkHostsKey)
  }

  public func endPrivateBrowsing() {
    privateDarkHosts.removeAll()
  }

  public func setSite(_ on: Bool, host: String, isPrivate: Bool) {
    sites.setNightShade(on ? .always : .disabled, for: host, isPrivate: isPrivate)
    applyAll()
  }

  public func watch(_ web: WebSession) {
    withObservationTracking {
      _ = web.revision
      _ = web.liveTabID
    } onChange: { [weak self, weak web] in
      Task { @MainActor in
        guard let self, let web else { return }
        self.installAll()
        self.watch(web)
      }
    }
    installAll()
  }

  public func installAll() {
    for (webView, isPrivate) in webViews() { install(in: webView, isPrivate: isPrivate) }
  }

  public func applyAll() {
    installAll()
    let world = WKContentWorld.world(name: NightShadeScript.worldName)
    for (webView, isPrivate) in webViews() {
      guard let host = webView.url?.host(), !host.isEmpty else { continue }
      let next = mode(for: host, isPrivate: isPrivate)
      if next == .disabled { onActiveChanged(webView, false) }
      webView.evaluateJavaScript(NightShadeScript.apply(next), in: nil, in: world, completionHandler: nil)
    }
  }

  func prepare(_ webView: WKWebView, host: String?, isPrivate: Bool) {
    install(in: webView, isPrivate: isPrivate)
    bake(startState(for: host, isPrivate: isPrivate), into: webView.configuration.userContentController)
  }

  func startState(for host: String?, isPrivate: Bool) -> NightShadeStart {
    let key = host.map(SiteStore.normalize) ?? ""
    guard !key.isEmpty else { return NightShadeStart(host: "", mode: .disabled, knownDark: false) }
    return NightShadeStart(host: key, mode: mode(for: key, isPrivate: isPrivate), knownDark: knownDark(for: key, isPrivate: isPrivate))
  }

  func bake(_ start: NightShadeStart, into controller: WKUserContentController) {
    let source = NightShadeScript.source(start)
    let scripts = controller.userScripts
    guard !scripts.contains(where: { $0.source == source }) else { return }
    let kept = scripts.filter { !$0.source.contains(NightShadeScript.marker) }
    controller.removeAllUserScripts()
    for script in kept { controller.addUserScript(script) }
    let world = WKContentWorld.world(name: NightShadeScript.worldName)
    controller.addUserScript(WKUserScript(source: source, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: world))
  }

  func install(in webView: WKWebView, isPrivate: Bool) {
    let controller = webView.configuration.userContentController
    guard !installed.contains(controller) else { return }
    installed.add(controller)
    let world = WKContentWorld.world(name: NightShadeScript.worldName)
    let replies = NightShadeReplies(
      isPrivate: isPrivate,
      resolve: { [weak self] host, isPrivate in
        guard let self else { return (.disabled, false) }
        return (self.mode(for: host, isPrivate: isPrivate), self.knownDark(for: host, isPrivate: isPrivate))
      },
      report: { [weak self] webView, host, isPrivate, active, dark in
        guard let self else { return }
        if let dark { self.recordTone(host: host, isPrivate: isPrivate, dark: dark) }
        if let webView { self.onActiveChanged(webView, active) }
      }
    )
    controller.addScriptMessageHandler(replies, contentWorld: world, name: NightShadeScript.handler)
    let start = startState(for: webView.url?.host(), isPrivate: isPrivate)
    bake(start, into: controller)
    guard webView.url != nil else { return }
    webView.evaluateJavaScript(NightShadeScript.source(start), in: nil, in: world, completionHandler: nil)
  }
}
