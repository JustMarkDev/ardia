#if canImport(UIKit) && canImport(WebKit)
import UIKit
import WebKit

final class LinkPreviewController: UIViewController {
  private let url: URL
  private let dataStore: WKWebsiteDataStore
  private let isPrivate: Bool

  init(url: URL, dataStore: WKWebsiteDataStore, isPrivate: Bool) {
    self.url = url
    self.dataStore = dataStore
    self.isPrivate = isPrivate
    super.init(nibName: nil, bundle: nil)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { nil }

  override func loadView() {
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = isPrivate ? dataStore : .default()
    configuration.allowsInlineMediaPlayback = false
    configuration.allowsPictureInPictureMediaPlayback = false
    configuration.allowsAirPlayForMediaPlayback = false
    configuration.mediaTypesRequiringUserActionForPlayback = .all
    configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
    configuration.applicationNameForUserAgent = WebSession.applicationName
    let preview = WKWebView(frame: .zero, configuration: configuration)
    preview.isUserInteractionEnabled = false
    preview.overrideUserInterfaceStyle = WebSession.shared.pageStyle
    preview.load(URLRequest(url: url))
    view = preview
    preferredContentSize = CGSize(width: 390, height: 560)
  }
}
#endif
