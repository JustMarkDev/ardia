#if canImport(UIKit) && canImport(WebKit)
import AVKit
import SwiftUI
import UIKit
import WebKit

public struct WebPictureInPicture: UIViewRepresentable {
  private let tab: WebTab

  public init(tab: WebTab) {
    self.tab = tab
  }

  public func makeUIView(context: Context) -> VideoHost {
    VideoHost(tab: tab)
  }

  public func updateUIView(_ host: VideoHost, context: Context) {}

  public static func dismantleUIView(_ host: VideoHost, coordinator: ()) {
    host.detach()
  }

  public final class VideoHost: UIView {
    private let tab: WebTab
    private let crop = UIView()
    private let page = UIView()
    private var videoRect = CGRect.zero

    init(tab: WebTab) {
      self.tab = tab
      super.init(frame: .zero)
      isUserInteractionEnabled = false
      accessibilityElementsHidden = true
      clipsToBounds = true
      crop.clipsToBounds = true
      addSubview(crop)
      crop.addSubview(page)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    fileprivate func detach() {
      if let view = tab.webView, view.superview === page { view.removeFromSuperview() }
    }

    public override func didMoveToWindow() {
      super.didMoveToWindow()
      guard window != nil, tab.state.isFloatingVideo, let view = tab.webView, view.superview !== page else { return }
      tab.movedToWindow(false)
      view.endEditing(true)
      page.frame = view.bounds
      view.frame = page.bounds
      page.addSubview(view)
      let world = WKContentWorld.world(name: PageScripts.mediaWorldName)
      view.callAsyncJavaScript(PageScripts.videoViewport, arguments: [:], in: tab.mediaFrame, in: world) { [weak self, weak view] result in
        guard let self, let view, view.superview === self.page, self.tab.state.isFloatingVideo else { return }
        if case .success(let value) = result, let box = value as? [Double], box.count == 5,
          box.allSatisfy(\.isFinite), box[2] >= 1, box[3] >= 1, box[4] >= 1 {
          let insets = view.obscuredContentInsets
          let scale = (view.bounds.width - insets.left - insets.right) / box[4]
          let rect = CGRect(x: insets.left + box[0] * scale, y: insets.top + box[1] * scale, width: box[2] * scale, height: box[3] * scale)
          self.videoRect = rect.intersection(view.bounds)
          self.setNeedsLayout()
          self.layoutIfNeeded()
        }
        self.tab.state.videoCropUnavailable = self.videoRect.isNull || self.videoRect.width < 1 || self.videoRect.height < 1
        if self.window?.windowScene?.activationState == .foregroundActive, AVPictureInPictureController.isPictureInPictureSupported() {
          self.tab.requestVideoPictureInPicture()
        }
      }
    }

    public override func layoutSubviews() {
      super.layoutSubviews()
      guard !bounds.isEmpty, !videoRect.isNull, videoRect.width >= 1, videoRect.height >= 1 else { return }
      let scale = min(bounds.width / videoRect.width, bounds.height / videoRect.height)
      crop.bounds = CGRect(origin: .zero, size: videoRect.size)
      crop.center = CGPoint(x: bounds.midX, y: bounds.midY)
      crop.transform = CGAffineTransform(scaleX: scale, y: scale)
      page.frame.origin = CGPoint(x: -videoRect.minX, y: -videoRect.minY)
    }
  }
}
#endif
