import Foundation
#if canImport(UIKit)
import QuartzCore
import UIKit
#endif

final class FrameDriver {
  private let step: (Double) -> Void
  #if canImport(UIKit)
  private var link: CADisplayLink?
  private var proxy: FrameProxy?
  #endif

  init(step: @escaping (Double) -> Void) {
    self.step = step
  }

  func start() {
    #if canImport(UIKit)
    guard link == nil else { return }
    let proxy = FrameProxy(step: step)
    let link = CADisplayLink(target: proxy, selector: #selector(FrameProxy.fire(_:)))
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    self.proxy = proxy
    self.link = link
    #endif
  }

  func stop() {
    #if canImport(UIKit)
    link?.invalidate()
    link = nil
    proxy = nil
    #endif
  }
}

#if canImport(UIKit)
final class FrameProxy: NSObject {
  let step: (Double) -> Void

  init(step: @escaping (Double) -> Void) {
    self.step = step
  }

  @objc func fire(_ link: CADisplayLink) {
    step(link.targetTimestamp)
  }
}
#endif
