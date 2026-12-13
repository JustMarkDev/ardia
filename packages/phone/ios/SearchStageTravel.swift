import ArdiaDesign
import ExpoModulesCore
import GameController
import QuartzCore
import SwiftUI
import UIKit

extension SearchStageView {
  static let earlyLeadWait: Duration = .milliseconds(500)
  static let travelRevealShare: Double = 0.5
  static let travelLandsAt: Double = 0.85
  static let landingFade = ArdiaDesign.MotionCurve.easeOut(duration: 0.12)

  var travels: Bool {
    docked && !reduceMotion && !keyboardUp && !isCommandBar
  }

  var panelGlass: SystemGlassView? { panel?.firstSystemGlass() }

  var panelFace: UIView? {
    if let glass = panelGlass { return glass }
    guard let id = panelFaceNativeId, let panel else { return nil }
    return Self.find(nativeId: id, in: panel)
  }

  var panelField: CGRect? {
    guard let panel, let face = panelFace, face.bounds.width > 0, let at = Self.restingOrigin(of: face, in: panel) else { return nil }
    let local = CGRect(origin: at, size: face.bounds.size)
    let origin = CGPoint(x: panel.center.x - panel.bounds.width / 2, y: panel.center.y - panel.bounds.height / 2)
    return local.offsetBy(dx: origin.x, dy: origin.y)
  }

  func lead(anchorId: String?, faceId: String?) {
    guard !isShown, !ledEarly, travels, let anchorId, window != nil else { return }
    anchorNativeId = anchorId
    faceNativeId = faceId
    guard let anchor = resolveAnchor() else { return }
    dropMorph()
    ledEarly = true
    beginTravel(from: anchor, resumed: nil)
    hideAnchor()
    showBackdrop(true)
    let generation = travelGeneration
    earlyLeadTimeout = Task { [weak self] in
      try? await Task.sleep(for: Self.earlyLeadWait)
      guard let self, !Task.isCancelled, self.travelGeneration == generation, self.ledEarly, !self.isShown else { return }
      self.ledEarly = false
      self.endTravel()
      self.showAnchor()
      self.backdrop.clear()
    }
  }

  func beginTravel(from anchor: StageAnchor, resumed: StageMorph.Start?) {
    travelGeneration &+= 1
    if let resumed {
      startLead(from: resumed.frame, radius: resumed.radius, tint: nil, rest: nil, words: nil)
    } else {
      let start = convert(anchor.frame, from: nil)
      let pieces = renderPieces(of: anchor)
      startLead(from: start, radius: corners.anchor(height: start.height), tint: anchorTint, interactive: anchorGlass?.interactive ?? false, rest: pieces.rest, words: pieces.words)
    }
    glueLeadToKeyboard()
    if PhoneTestBuild.isOn { NSLog("PAGELAB time stage lead %.0f", Date().timeIntervalSince1970 * 1000) }
  }

  static func animatingDuringMount(_ changes: () -> Void) {
    let enabled = UIView.areAnimationsEnabled
    UIView.setAnimationsEnabled(true)
    changes()
    UIView.setAnimationsEnabled(enabled)
  }

  func riseFromBar() {
    travelGeneration &+= 1
    let field = estimatedField(from: CGRect(x: 0, y: 0, width: 0, height: fieldCenter * 2))
    let height = field.height
    let width = field.width * Self.barRiseWidthShare
    let start = CGRect(x: field.midX - width / 2, y: bounds.height - max(safeBottom, cardPlace.cardGap) - height, width: width, height: height)
    startLead(from: start, radius: corners.field(height: height), tint: nil, rest: nil, words: nil)
    glueLeadToKeyboard()
  }

  static let barRiseWidthShare: CGFloat = 0.6

  var anchorGlass: SystemGlassView? {
    guard let id = anchorNativeId, let root = window, let view = Self.find(nativeId: id, in: root) else { return nil }
    return view.firstSystemGlass()
  }

  var anchorTint: UIColor? {
    guard let glass = anchorGlass else { return nil }
    if let tint = glass.tint { return tint }
    return SystemGlassRules.usesIncognitoFallbackTint(incognito: glass.incognito, hasExplicitTint: false, backdrop: glass.backdrop) ? StageMorphView.incognitoGlassTint : nil
  }

  func dropMorphKeepingLead() {
    cancelPendingFlight()
    morph?.remove()
    morph = nil
    fadingMorph?.remove()
    fadingMorph = nil
  }

  func hideAnchor() {
    guard let id = anchorNativeId, let root = window, let view = Self.find(nativeId: id, in: root) else { return }
    if let hidden = hiddenAnchor {
      if hidden.view === view { return }
      showAnchor()
    }
    hiddenAnchor = (view, view.alpha)
    UIView.performWithoutAnimation { view.alpha = 0 }
  }

  func showAnchor() {
    guard let hidden = hiddenAnchor else { return }
    hiddenAnchor = nil
    UIView.performWithoutAnimation { hidden.view.alpha = hidden.alpha }
  }

  func attachBackdrop() {
    guard let id = backdropNativeId, let host = Self.find(nativeId: id, in: self) else { return }
    backdrop.attach(to: host, style: look.panelStyle)
  }

  func showBackdrop(_ shown: Bool) {
    guard backdropNativeId != nil else {
      backdrop.clear()
      return
    }
    attachBackdrop()
    backdrop.show(shown, on: StageLead.travel, reduced: reduceMotion, clarity: look.clarity)
  }

  func placeLead(offset: CGFloat) {
    guard travelling, let lead else { return }
    if let face = panelFace, face.alpha != 0 { UIView.performWithoutAnimation { face.alpha = 0 } }
    guard let field = panelField else { return }
    lead.grow(to: field, radius: corners.field(height: field.height))
    lead.lift(to: field.midY + offset)
    if !lead.aimed, lead.hasActiveWords, let landing = wordsLanding(in: field) { lead.aimWords(at: landing) }
  }

  func wordsLanding(in fieldFrame: CGRect) -> StageWordsLanding? {
    guard let lead, lead.hasActiveWords, let words = lead.wordsText, let face = panelFace, let view = stageField else { return nil }
    let field = view.field
    let text = field.text ?? ""
    guard let range = text.range(of: words) else { return nil }
    let font = field.font ?? .systemFont(ofSize: 17)
    let prefix = (String(text[..<range.lowerBound]) as NSString).size(withAttributes: [.font: font]).width
    let rect = field.textRect(forBounds: view.bounds)
    let area = rect.minX.isFinite && rect.width.isFinite ? rect : view.bounds
    guard view.bounds.height > 0, let panel, let fieldAt = Self.restingOrigin(of: view, in: panel), let faceAt = Self.restingOrigin(of: face, in: panel) else { return nil }
    let point = CGPoint(x: fieldAt.x + area.minX + prefix - faceAt.x, y: fieldAt.y + area.midY - faceAt.y)
    return StageWordsLanding(leading: fieldFrame.minX + point.x, midY: lead.anchorMidY - fieldFrame.height / 2 + point.y, pointSize: font.pointSize)
  }

  static func restingOrigin(of view: UIView, in ancestor: UIView) -> CGPoint? {
    var origin = CGPoint.zero
    var current: UIView? = view
    while let piece = current, piece !== ancestor {
      origin.x += piece.center.x - piece.bounds.width / 2
      origin.y += piece.center.y - piece.bounds.height / 2
      guard let parent = piece.superview else { return nil }
      origin.x -= parent.bounds.minX
      origin.y -= parent.bounds.minY
      current = parent
    }
    return current == nil ? nil : origin
  }

  func armTravelFallback() {
    travelFallback?.cancel()
    let generation = travelGeneration
    let wait: Duration = GCKeyboard.coalesced == nil ? Self.keyboardAnticipation : .zero
    travelFallback = Task { [weak self] in
      try? await Task.sleep(for: wait)
      guard let self, !Task.isCancelled, self.travelGeneration == generation, self.travelling, self.isShown, !self.isClosing, !self.keyboardUp else { return }
      self.stopAnticipating()
      self.unglueLead("fallback")
      self.move(.spring(Motion.smoothSpring, velocity: 0)) { self.hasLanded = true }
      let duration = Motion.smoothSpring.settlingDuration
      let arrival = self.travelStartup.fallbackArrived(duration: duration, revealShare: Self.travelRevealShare, landsAt: Self.travelLandsAt)
      self.revealTravel(after: arrival.revealDelay, over: arrival.revealDuration, emitsReveal: arrival.emitsReveal)
      self.watchLanding(after: arrival.landAfter)
    }
  }

  func watchFieldEdit(on field: CompletingFieldView) {
    clearFieldEditWatch()
    watchedField = field
    field.onEditAccepted = { [weak self] in self?.endWordsHandoffForEdit() }
  }

  func clearFieldEditWatch() {
    watchedField?.onEditAccepted = nil
    watchedField = nil
  }

  func endWordsHandoffForEdit() {
    guard travelling, travelReveal.acceptEdit() else { return }
    clearFieldEditWatch()
    lead?.dropWords()
    if let id = revealNativeId, let reveal = Self.find(nativeId: id, in: self) {
      UIView.performWithoutAnimation {
        reveal.layer.removeAllAnimations()
        reveal.layer.opacity = 1
      }
    }
  }

  func revealTravel(after delay: TimeInterval, over duration: TimeInterval, emitsReveal: Bool = true) {
    let shouldEmit = emitsReveal && !hasRevealed
    hasRevealed = true
    revealsContents = true
    stopWaitingForContent()
    let base = CACurrentMediaTime()
    let curve = ArdiaDesign.MotionCurve.easeOut(duration: duration)
    let ids: [String?] = travelReveal.revealsFieldWithRows ? [revealNativeId, rowsRevealNativeId] : [rowsRevealNativeId]
    for id in ids.compactMap({ $0 }) {
      Self.find(nativeId: id, in: self)?.restartStageOpacityFade(to: 1, after: delay, from: base, curve: curve)
    }
    if shouldEmit { onReveal(["late": false]) }
  }

  func arriveTravel(_ arrival: StageTravelStartup.Arrival) {
    travelFallback?.cancel()
    if !leadRidesKeyboard { glueLeadToKeyboard() }
    revealTravel(after: arrival.revealDelay, over: arrival.revealDuration, emitsReveal: arrival.emitsReveal)
    watchLanding(after: arrival.landAfter)
  }

  func settleForReduceMotion() {
    let handsOffWords = travelReveal.handsOffWordsOnLanding && lead?.hasActiveWords == true
    switch StageReduceMotionSettle.action(
      travelling: travelling,
      ledEarly: ledEarly,
      isShown: isShown,
      isClosing: isClosing,
      isStarted: isStarted,
      hasLanded: hasLanded,
      hasRevealed: hasRevealed,
      handsOffWords: handsOffWords
    ) {
    case .none:
      break
    case .cancelEarlyLead:
      endTravel()
      showAnchor()
      backdrop.clear()
    case .settleTravel(let setLanded, let revealContents, let snapFieldReveal, let releaseWordsSelection):
      if releaseWordsSelection {
        stageField?.showStart()
        stageField?.releaseSelection()
      }
      endTravel()
      if setLanded { hasLanded = true }
      if revealContents {
        revealsContents = true
        revealIfReady()
      }
      if snapFieldReveal, let id = revealNativeId, let reveal = Self.find(nativeId: id, in: self) {
        UIView.performWithoutAnimation {
          reveal.layer.removeAllAnimations()
          reveal.layer.opacity = 1
        }
      }
      place()
    }
  }

  func watchLanding(after duration: TimeInterval) {
    landingWatch?.cancel()
    let generation = travelGeneration
    landingWatch = Task { [weak self] in
      try? await Task.sleep(for: .seconds(duration))
      guard let self, !Task.isCancelled, self.travelGeneration == generation else { return }
      self.land()
    }
  }

  func land() {
    guard travelling, isShown, !isClosing, let lead else { return }
    travelling = false
    unglueLead("land")
    travelFallback?.cancel()
    travelFallback = nil
    landingWatch?.cancel()
    landingWatch = nil
    clearFieldEditWatch()
    place()
    if let face = panelFace { UIView.performWithoutAnimation { face.alpha = 1 } }
    guard travelReveal.handsOffWordsOnLanding, lead.hasActiveWords else {
      lead.end()
      if PhoneTestBuild.isOn { NSLog("PAGELAB time stage landed %.0f", Date().timeIntervalSince1970 * 1000) }
      return
    }
    let field = stageField
    field?.showStart()
    if let id = revealNativeId, let reveal = Self.find(nativeId: id, in: self) {
      reveal.restartStageOpacityFade(to: 1, after: 0, from: CACurrentMediaTime(), curve: Self.landingFade)
    }
    lead.handOff(wordsFade: Self.landingFade) { field?.releaseSelection() }
    if PhoneTestBuild.isOn { NSLog("PAGELAB time stage landed %.0f", Date().timeIntervalSince1970 * 1000) }
  }

  func endTravel() {
    travelling = false
    travelGeneration &+= 1
    unglueLead("end")
    travelStartup.reset()
    travelReveal = StageTravelReveal()
    clearFieldEditWatch()
    landingWatch?.cancel()
    landingWatch = nil
    travelFallback?.cancel()
    travelFallback = nil
    earlyLeadTimeout?.cancel()
    earlyLeadTimeout = nil
    ledEarly = false
    stageField?.cancelHeldSelection()
    endLead()
    if let face = panelFace, face.alpha == 0 { UIView.performWithoutAnimation { face.alpha = 1 } }
  }
}
