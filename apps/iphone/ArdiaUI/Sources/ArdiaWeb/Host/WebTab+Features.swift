#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import ArdiaShell
import ArdiaSystem
import Foundation
import UIKit
import WebKit

extension WebTab {
  public var pageInfo: PageInfo {
    let zoom = state.zoom
    let canAct = state.failure == nil && webView != nil
    return PageInfo(
      tabID: id,
      url: state.failure?.failingURL ?? state.url,
      title: state.title,
      host: state.barHost,
      isPrivate: isPrivate,
      isNotSecure: state.shownSecurity.isNotSecure,
      isLoading: state.isLoading,
      hasFailed: state.failure != nil,
      canGoBack: state.canGoBack,
      canGoForward: state.canGoForward,
      canFind: canAct,
      shareableURL: state.shareableURL,
      isReaderAvailable: state.isReadable,
      isReaderShown: state.reader != nil,
      zoomPercent: zoom.percent,
      canZoomIn: canAct && zoom.canZoomIn,
      canZoomOut: canAct && zoom.canZoomOut,
      isDesktopSite: state.isDesktopSite,
      canPrint: canAct && state.hasPainted,
      canSummarize: state.isReadable && (session?.summarizer != nil),
      canHideItems: canAct && state.canHideItems,
      hiddenItemCount: state.hiddenCount
    )
  }

  func pageChangedForFeatures() {
    readerTask?.cancel()
    summaryTask?.cancel()
    state.reader = nil
    state.summary = nil
    state.summarySnapshot = nil
    state.loginOffer = nil
    loginArmed.documentChanged()
    state.isDesktopSite = desktopSite(for: webView?.url)
    let remembered = SiteZoomMemory(sites: session?.sites).zoom(for: webView?.url?.host(percentEncoded: false), isPrivate: isPrivate)
    if state.zoom != remembered { state.zoom = remembered }
    let scale = CGFloat(state.zoom.scale)
    if let webView, webView.pageScale != scale { webView.pageScale = scale }
    installPinchToSummarize()
  }

  public func zoom(_ change: PageZoomChange) {
    state.zoom = state.zoom.applying(change)
    webView?.pageScale = CGFloat(state.zoom.scale)
    SiteZoomMemory(sites: session?.sites).store(state.zoom, for: webView?.url?.host(percentEncoded: false), isPrivate: isPrivate)
  }

  func desktopSite(for url: URL?) -> Bool {
    guard let host = url?.host(percentEncoded: false) else { return false }
    guard let sites = session?.sites else { return desktopSiteHost == host }
    return sites.entry(for: host, isPrivate: isPrivate).desktopSite == true
  }

  public func setDesktopSite(_ enabled: Bool) {
    guard let url = webView?.url, NavigationPolicy.isWebPage(url), let host = url.host(percentEncoded: false),
      state.isDesktopSite != enabled else { return }
    if let sites = session?.sites {
      sites.update(host, isPrivate: isPrivate) { $0.desktopSite = enabled ? true : nil }
    } else {
      desktopSiteHost = enabled ? host : nil
    }
    state.isDesktopSite = enabled
    webView?.load(URLRequest(url: url))
  }

  public func printPage() {
    guard let webView, state.failure == nil else { return }
    let controller = UIPrintInteractionController.shared
    let info = UIPrintInfo.printInfo()
    info.jobName = state.title.isEmpty ? state.barHost : state.title
    info.outputType = .general
    controller.printInfo = info
    controller.printFormatter = webView.viewPrintFormatter()
    controller.present(animated: true)
  }

  public func showReader() {
    guard let webView, state.isReadable else { return }
    state.reader = .loading
    readerTask?.cancel()
    let generation = loginArmed.document
    let pageURL = webView.url
    let allowsImages = !isPrivate
    readerTask = Task { [weak self, weak webView] in
      guard let webView else { return }
      let body = try? await webView.callAsyncJavaScript(ReaderScripts.extract, arguments: [:], in: nil, contentWorld: .world(name: ReaderScripts.worldName))
      guard let self, !Task.isCancelled, self.loginArmed.document == generation, self.state.reader == .loading else { return }
      if let article = ReaderArticle.parse(body, pageURL: pageURL, allowsImages: allowsImages) {
        self.state.reader = .article(article)
      } else {
        self.state.reader = .notFound
      }
    }
  }

  public func hideReader() {
    readerTask?.cancel()
    state.reader = nil
  }

  public func closeMiniPlayer() {
    guard state.media != nil, !state.isMiniPlayerDismissed else { return }
    state.isMiniPlayerDismissed = true
    session?.mediaChanged(self)
  }

  func closeFromSwipe() {
    session?.closeRequested(self)
  }

  func receiveLogin(_ message: WKScriptMessage) {
    guard message.webView === webView, !isPrivate, message.frameInfo.isMainFrame, message.world.name == PasswordScripts.worldName,
      let report = LoginReport.parse(message.body), loginArmed.accepts(report, at: ProcessInfo.processInfo.systemUptime),
      let session, state.isLive, state.failure == nil, state.shownSecurity == .secure,
      let origin = LoginOrigin(url: webView?.url),
      message.frameInfo.securityOrigin.protocol == "https",
      message.frameInfo.securityOrigin.host.lowercased() == webView?.url?.host(percentEncoded: false)?.lowercased()
    else { return }
    let generation = loginArmed.document
    switch report {
    case .focus:
      Task { [weak self] in
        let logins = await session.loginVault.logins(for: origin)
        guard let self, self.loginArmed.document == generation, !logins.isEmpty else { return }
        self.state.loginOffer = LoginOffer(origin: origin, logins: logins)
      }
    case .blur, .gone:
      break
    case .submit(_, _, let username, let password):
      let vault = session.loginVault
      guard vault.offersToSave, !session.neverSave.contains(origin) else { return }
      Task { [weak self] in
        let decision = await vault.decide(origin: origin, username: username, password: password)
        guard let self, self.loginArmed.document == generation || decision != .none, decision != .none else { return }
        let offer = SaveOffer(id: UUID(), origin: origin, username: username, isUpdate: decision == .update)
        self.session?.holdPendingSave(offer, password: password)
        self.state.saveOffer = offer
      }
    }
  }

  public func fill(_ login: SavedLogin) {
    guard let offer = state.loginOffer, let webView, let session else { return }
    let generation = loginArmed.document
    state.loginOffer = nil
    Task { [weak self, weak webView] in
      guard let secret = await session.loginVault.password(for: login, origin: offer.origin), let self, let webView,
        self.loginArmed.document == generation, LoginOrigin(url: webView.url) == offer.origin
      else { return }
      _ = try? await webView.callAsyncJavaScript(
        PasswordScripts.fill, arguments: ["username": login.username, "secret": secret], in: nil, contentWorld: .world(name: PasswordScripts.worldName)
      )
      _ = self.session?.haptics?.play(.success)
    }
  }

  public func dismissLoginOffer() {
    state.loginOffer = nil
  }

  public func answerSave(_ offer: SaveOffer, save: Bool) {
    guard state.saveOffer?.id == offer.id else { return }
    state.saveOffer = nil
    guard let session else { return }
    if save {
      session.commitPendingSave(offer)
    } else {
      session.declinePendingSave(offer)
    }
  }
}
#endif

#if canImport(UIKit) && canImport(WebKit)
public enum PageOverlayPreview: String, Sendable {
  case save
  case fill
  case reader
  case summary
}

extension WebTab {
  public func showOverlayPreview(_ preview: PageOverlayPreview) {
    guard let origin = LoginOrigin(url: URL(string: "https://accounts.example.com")) else { return }
    switch preview {
    case .save:
      state.saveOffer = SaveOffer(id: UUID(), origin: origin, username: "sam@example.com", isUpdate: false)
    case .fill:
      state.loginOffer = LoginOffer(origin: origin, logins: [SavedLogin(id: "1", username: "sam@example.com", profile: "Personal")])
    case .reader:
      session?.toggleReader()
    case .summary:
      if session?.summarizer == nil { state.summary = .unavailable(.turnedOff) } else { summarize() }
    }
  }
}
#endif
