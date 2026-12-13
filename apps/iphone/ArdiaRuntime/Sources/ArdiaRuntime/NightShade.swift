import ArdiaCoreKit
import ArdiaShell
import ArdiaWeb
import Foundation
import Observation
import UIKit
import WebKit

nonisolated enum NightShadeScript {
  static let worldName = "ArdiaNightShade"
  static let handler = "ardiaNightShade"
  static let marker = "__ardiaNightShade"

  static func apply(_ mode: SiteNightShade) -> String {
    "window.\(marker) && window.\(marker)(\"\(mode.rawValue)\")"
  }

  static let source = #"""
  (() => {
    if (window.__ardiaNightShade) return;
    const STYLE_ID = "ardia-night-shade";
    const CSS = "html{filter:invert(1) hue-rotate(180deg) contrast(0.8)!important;background-color:#fff!important}" +
      "img,video,canvas,picture,iframe,embed,object,svg image,:not(html)[style*=\"background-image\"]{filter:invert(1) hue-rotate(180deg)!important}" +
      "picture img{filter:none!important}";
    let mode = "disabled";
    const prefersDark = window.matchMedia("(prefers-color-scheme: dark)");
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
      if (!wanted()) return setStyle(false);
      setStyle(false);
      setStyle(pageIsLight());
    };
    window.__ardiaNightShade = (next) => {
      if (next === "disabled" || next === "automatic" || next === "always") mode = next;
      settle();
    };
    prefersDark.addEventListener("change", settle);
    const whenReady = () => {
      if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", settle, { once: true });
        window.addEventListener("load", settle, { once: true });
      } else {
        settle();
      }
    };
    (async () => {
      try {
        const answer = await window.webkit.messageHandlers.ardiaNightShade.postMessage({ type: "nightShade" });
        if (answer === "automatic" || answer === "always") mode = answer;
      } catch (e) {}
      whenReady();
    })();
  })();
  """#
}

final class NightShadeReplies: NSObject, WKScriptMessageHandlerWithReply {
  private let isPrivate: Bool
  private let resolve: (String, Bool) -> SiteNightShade

  init(isPrivate: Bool, resolve: @escaping (String, Bool) -> SiteNightShade) {
    self.isPrivate = isPrivate
    self.resolve = resolve
  }

  func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) async -> (Any?, String?) {
    guard message.frameInfo.isMainFrame, let host = message.webView?.url?.host() ?? message.frameInfo.request.url?.host(), !host.isEmpty else {
      return (SiteNightShade.disabled.rawValue, nil)
    }
    return (resolve(host, isPrivate).rawValue, nil)
  }
}

@Observable
public final class NightShadeController {
  @ObservationIgnored private let sites: SiteStore
  @ObservationIgnored private let globalMode: () -> SiteNightShade
  @ObservationIgnored private let webViews: () -> [(webView: WKWebView, isPrivate: Bool)]
  @ObservationIgnored private var installed = NSHashTable<WKUserContentController>.weakObjects()

  public init(sites: SiteStore, globalMode: @escaping () -> SiteNightShade, webViews: @escaping () -> [(webView: WKWebView, isPrivate: Bool)]) {
    self.sites = sites
    self.globalMode = globalMode
    self.webViews = webViews
  }

  public static func live(sites: SiteStore, runtime: CoreRuntime, web: WebSession, model: AppModel) -> NightShadeController {
    NightShadeController(
      sites: sites,
      globalMode: { SettingsBridge.nightShade(runtime.client?.settings.get(key: .nightShade) ?? .unset) },
      webViews: { [weak web, weak model] in
        guard let web, let model else { return [] }
        return model.tabs.tabs.compactMap { tab in web.existingTab(tab.id)?.webView.map { ($0, tab.isPrivate) } }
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
      webView.evaluateJavaScript(NightShadeScript.apply(mode(for: host, isPrivate: isPrivate)), in: nil, in: world, completionHandler: nil)
    }
  }

  func install(in webView: WKWebView, isPrivate: Bool) {
    let controller = webView.configuration.userContentController
    guard !installed.contains(controller) else { return }
    installed.add(controller)
    let world = WKContentWorld.world(name: NightShadeScript.worldName)
    let replies = NightShadeReplies(isPrivate: isPrivate) { [weak self] host, isPrivate in
      self?.mode(for: host, isPrivate: isPrivate) ?? .disabled
    }
    controller.addScriptMessageHandler(replies, contentWorld: world, name: NightShadeScript.handler)
    controller.addUserScript(WKUserScript(source: NightShadeScript.source, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: world))
    guard webView.url != nil else { return }
    webView.evaluateJavaScript(NightShadeScript.source, in: nil, in: world, completionHandler: nil)
  }
}
