import QuartzCore
import UIKit

@MainActor
private final class StageGlueProxy: NSObject {
  weak var owner: SearchStageView?

  init(owner: SearchStageView) {
    self.owner = owner
  }

  @objc func tick(_ link: CADisplayLink) {
    guard let owner else {
      link.invalidate()
      return
    }
    owner.keyboardGlueTick()
  }
}

extension SearchStageView {
  static let landingGrace: TimeInterval = 0.35
  static let settledWithin: CGFloat = 0.15

  func probeKeyboard() {
    keyboardProbe.isHidden = true
    keyboardProbe.isUserInteractionEnabled = false
    keyboardProbe.accessibilityElementsHidden = true
    keyboardProbe.translatesAutoresizingMaskIntoConstraints = false
    addSubview(keyboardProbe)
    keyboardLayoutGuide.usesBottomSafeArea = false
    NSLayoutConstraint.activate([
      keyboardProbe.leadingAnchor.constraint(equalTo: leadingAnchor),
      keyboardProbe.widthAnchor.constraint(equalToConstant: 1),
      keyboardProbe.heightAnchor.constraint(equalToConstant: 1),
      keyboardProbe.topAnchor.constraint(equalTo: keyboardLayoutGuide.topAnchor),
    ])
  }

  var keyboardTop: CGFloat { bounds.height - keyboardHeightNow }

  var liveKeyboardTop: CGFloat {
    if abs(keyboardProbe.frame.minY - keyboardTop) < 2 { return (keyboardProbe.layer.presentation() ?? keyboardProbe.layer).frame.minY }
    return bounds.height - (keyboardSentinel.layer.presentation() ?? keyboardSentinel.layer).position.y
  }

  var leadRidesKeyboard: Bool { keyboardGlue != nil }

  func glueLeadToKeyboard() {
    keyboardGlue?.invalidate()
    keyboardGlue = nil
    guard window != nil else { return }
    if PhoneTestBuild.isOn { NSLog("PAGELAB glue on travelling=%d early=%d", travelling ? 1 : 0, ledEarly ? 1 : 0) }
    let link = CADisplayLink(target: StageGlueProxy(owner: self), selector: #selector(StageGlueProxy.tick(_:)))
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    keyboardGlue = link
  }

  func unglueLead(_ why: String) {
    if PhoneTestBuild.isOn, keyboardGlue != nil { NSLog("PAGELAB glue off %@ travelling=%d early=%d lead=%d", why, travelling ? 1 : 0, ledEarly ? 1 : 0, lead == nil ? 0 : 1) }
    keyboardGlue?.invalidate()
    keyboardGlue = nil
  }

  func keyboardGlueTick() {
    guard window != nil, let lead, travelling || ledEarly else { return unglueLead("tick") }
    guard keyboardUp, let field = panelField else { return }
    let rest = field.offsetBy(dx: 0, dy: trayOffset)
    let gap = keyboardTop - rest.maxY
    let live = liveKeyboardTop
    if !lead.followsKeyboard { lead.ride(bottom: live - gap) }
    if PhoneTestBuild.isOn { logGlue(lead: lead, keyboard: live, gap: gap) }
    guard travelling, abs(live - keyboardTop) < Self.settledWithin, lead.rests(at: rest, within: Self.settledWithin), fieldShown(at: rest) else { return }
    land()
  }

  private func fieldShown(at rest: CGRect) -> Bool {
    guard let face = panelFace, let drawn = face.layer.presentation() else { return true }
    return abs((layer.presentation() ?? layer).convert(drawn.bounds, from: drawn).maxY - rest.maxY) < Self.settledWithin
  }

  private func logGlue(lead: StageLead, keyboard: CGFloat, gap: CGFloat) {
    let shown = lead.bottomAfterRide
    var field = Double.nan
    if let face = panelFace, let drawn = face.layer.presentation() {
      field = Double((layer.presentation() ?? layer).convert(drawn.bounds, from: drawn).maxY)
    }
    NSLog("PAGELAB glue t=%.4f keyboard=%.2f lead=%.2f gap=%.2f field=%.2f", CACurrentMediaTime(), keyboard, shown, keyboard - shown, field)
  }
}
