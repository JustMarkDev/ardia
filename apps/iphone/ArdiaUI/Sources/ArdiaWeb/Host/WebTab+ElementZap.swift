#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import ArdiaShell
import Foundation
import UIKit
import WebKit

extension WebTab {
  var zapHost: String? {
    guard state.failure == nil, let url = webView?.url, NavigationPolicy.isWebPage(url) else { return nil }
    return url.host(percentEncoded: false)?.lowercased()
  }

  public var isZapping: Bool { state.isZapping }
  public var canWidenZap: Bool { state.zap?.canWiden ?? false }
  public var canNarrowZap: Bool { state.zap?.canNarrow ?? false }
  public var canHideZap: Bool { state.zap?.canHide ?? false }
  public var canUndoZap: Bool { state.zap?.canUndo ?? false }
  public var hiddenCount: Int { state.hiddenCount }

  public func startElementZap() {
    guard state.zap == nil, state.canHideItems, zapHost != nil else { return }
    if state.isFindPresented { dismissFind() }
    state.zap = ElementZapSession()
    runZap(.start)
  }

  public func widenElementZap() {
    guard let selector = state.zap?.widen() else { return }
    runZap(.highlight, selector: selector)
    _ = session?.haptics?.play(.selection)
  }

  public func narrowElementZap() {
    guard let selector = state.zap?.narrow() else { return }
    runZap(.highlight, selector: selector)
    _ = session?.haptics?.play(.selection)
  }

  public func hideElementZap() {
    guard let host = zapHost, let picked = state.zap?.selected else { return }
    guard ElementZapSelector.canAdd(picked, to: state.hiddenSelectors) else {
      session?.model?.toasts.show(
        Toast(
          key: "hide-item-limit", title: String(localized: "Ardia can hide up to \(ElementZapSelector.mostPerHost) items on a site."),
          tone: .warning, outcome: .warning))
      return
    }
    guard let selector = state.zap?.hide() else { return }
    if !state.hiddenSelectors.contains(selector) { state.hiddenSelectors.append(selector) }
    state.hiddenSelectorsHost = host
    zapEdits &+= 1
    runZap(.hide, selector: selector)
    _ = session?.haptics?.play(.commit)
    guard !isPrivate else { return }
    writeHiddenElements { [weak self] store in
      guard !(await store.hide(selector, on: host)) else { return }
      self?.session?.model?.toasts.show(
        Toast(key: "hide-item-failed", title: String(localized: "Ardia couldn’t remember this hidden item."), tone: .warning, outcome: .error))
    }
  }

  public func undoElementZap() {
    guard let host = zapHost, let selector = state.zap?.undo() else { return }
    state.hiddenSelectors.removeAll { $0 == selector }
    zapEdits &+= 1
    let edit = zapEdits
    runZap(.restore, selector: selector)
    runZap(.highlight, selector: "")
    _ = session?.haptics?.play(.selection)
    guard !isPrivate else { return }
    writeHiddenElements { [weak self] store in
      guard !(await store.unhide(selector, on: host)) else { return }
      self?.restoreFailed([selector], on: host, edit: edit)
    }
  }

  public func finishElementZap() {
    guard state.zap != nil else { return }
    state.zap = nil
    runZap(.stop)
  }

  public func showHiddenItems() {
    guard let host = zapHost else { return }
    let shown = state.hiddenSelectorsHost == host ? state.hiddenSelectors : []
    state.hiddenSelectors = []
    state.hiddenSelectorsHost = host
    state.zap?.forgetUndo()
    zapEdits &+= 1
    let edit = zapEdits
    runZap(.apply)
    if !shown.isEmpty { _ = session?.haptics?.play(.success) }
    guard !isPrivate else { return }
    writeHiddenElements { [weak self] store in
      guard !(await store.unhideAll(on: host)) else { return }
      self?.restoreFailed(shown, on: host, edit: edit)
    }
  }

  private func writeHiddenElements(_ write: @escaping @MainActor (any HiddenElementStore) async -> Void) {
    guard let store = session?.hiddenElements else { return }
    let previous = zapWrites
    zapWrites = Task {
      await previous?.value
      await write(store)
    }
  }

  private func restoreFailed(_ selectors: [String], on host: String, edit: Int) {
    guard zapEdits == edit else { return }
    session?.model?.toasts.show(
      Toast(key: "show-hidden-failed", title: String(localized: "Ardia couldn’t show hidden items again."), tone: .warning, outcome: .error))
    guard zapHost == host, state.hiddenSelectorsHost == host else { return }
    let kept = ElementZapSelector.restoring(selectors, into: state.hiddenSelectors)
    guard kept != state.hiddenSelectors else { return }
    state.hiddenSelectors = kept
    zapEdits &+= 1
    runZap(.apply, selectors: kept)
  }

  func elementZapPageChanged() {
    zapTask?.cancel()
    zapTask = nil
    if state.zap != nil { state.zap = nil }
    guard let host = zapHost else {
      if !state.hiddenSelectors.isEmpty { state.hiddenSelectors = [] }
      state.hiddenSelectorsHost = nil
      return
    }
    if state.hiddenSelectorsHost == host, !state.hiddenSelectors.isEmpty {
      runZap(.apply, selectors: state.hiddenSelectors)
    } else if state.hiddenSelectorsHost != host {
      state.hiddenSelectors = []
      state.hiddenSelectorsHost = host
    }
    loadHiddenElements(for: host)
  }

  private func loadHiddenElements(for host: String) {
    guard let store = session?.hiddenElements else { return }
    let document = loginArmed.document
    let edits = zapEdits
    let writes = zapWrites
    zapTask = Task { [weak self] in
      await writes?.value
      let loaded = await store.selectors(for: host)
      guard let self, !Task.isCancelled, self.loginArmed.document == document, self.zapHost == host else { return }
      guard self.zapEdits == edits else {
        self.loadHiddenElements(for: host)
        return
      }
      self.zapTask = nil
      guard let loaded else { return }
      let saved = ElementZapSelector.sanitized(all: loaded)
      let merged = self.isPrivate ? ElementZapSelector.sanitized(all: saved + self.state.hiddenSelectors) : saved
      if merged != self.state.hiddenSelectors { self.state.hiddenSelectors = merged }
      self.runZap(.apply, selectors: merged)
    }
  }

  func reapplyHiddenElements() {
    guard !state.hiddenSelectors.isEmpty, state.hiddenSelectorsHost == zapHost else { return }
    runZap(.apply, selectors: state.hiddenSelectors)
  }

  func receiveZap(_ message: WKScriptMessage) {
    guard message.webView === webView, message.frameInfo.isMainFrame, message.world.name == ElementZapScript.worldName, state.zap != nil else { return }
    let ladder = ElementZapLadder(message: message.body)
    let selector = state.zap?.pick(ladder)
    runZap(.highlight, selector: selector ?? "")
    _ = session?.haptics?.play(selector == nil ? .warning : .selection)
  }

  private func runZap(_ command: ElementZapScript.Command, selectors: [String] = [], selector: String = "") {
    guard let webView else { return }
    if command == .apply, selectors.isEmpty, !hasInstalledZap { return }
    hasInstalledZap = true
    webView.callAsyncJavaScript(
      ElementZapScript.source(for: command, selectors: selectors),
      arguments: ElementZapScript.arguments(command, selectors: selectors, selector: selector), in: nil,
      in: .world(name: ElementZapScript.worldName)
    ) { _ in }
  }
}
#endif
