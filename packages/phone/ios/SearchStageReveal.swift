import ArdiaDesign
import ExpoModulesCore
import GameController
import QuartzCore
import SwiftUI
import UIKit

extension SearchStageView {
  func endEmergence() {
    revealHold?.cancel()
    revealHold = nil
    if let panel { emergence?.end(on: panel) }
    emergence = nil
    if !revealsContents { revealsContents = true }
    revealIfReady()
  }

  func startWaitingForContent() {
    stopWaitingForContent()
    revealDeadline = Task { [weak self] in
      try? await Task.sleep(for: Self.contentDeadline)
      guard let self, !Task.isCancelled, isShown, !hasRevealed else { return }
      if !contentIsLaidOut, PhoneTestBuild.isOn { NSLog("ARDIA_SEARCH_STAGE content not laid out 250 ms after shown") }
      contentIsLate = !contentIsLaidOut
      revealIfReady()
      try? await Task.sleep(for: Self.contentCap)
      guard !Task.isCancelled, isShown, !isStarted else { return }
      contentGaveUp = true
      startIfLaidOut()
    }
    let link = CADisplayLink(target: self, selector: #selector(contentTick))
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    revealLink = link
  }

  func stopWaitingForContent() {
    revealDeadline?.cancel()
    revealDeadline = nil
    revealLink?.invalidate()
    revealLink = nil
  }

  @objc func contentTick() {
    if backdrop.isShown, !backdrop.isAttached { attachBackdrop() }
    if travelling, let face = panelFace, face.alpha != 0 { UIView.performWithoutAnimation { face.alpha = 0 } }
    startIfLaidOut()
    focusField()
    revealIfReady()
  }

  var contentIsLaidOut: Bool {
    guard let content = panel?.content else { return false }
    return content.bounds.width > 0 && content.bounds.height > 0
  }

  func revealIfReady() {
    guard isShown, isStarted, !hasRevealed, revealsContents, contentIsLaidOut || contentIsLate else { return }
    reveal(late: contentIsLate)
  }

  func reveal(late: Bool) {
    guard !hasRevealed else { return }
    hasRevealed = true
    stopWaitingForContent()
    let base = CACurrentMediaTime()
    emergence?.fadeFace(from: base)
    fadeInReveals(from: base)
    onReveal(["late": late])
    place()
  }

  func revealContentsAfterUnfold() {
    guard !revealsContents, revealHold == nil else { return }
    revealHold = Task { [weak self] in
      try? await Task.sleep(for: .seconds(Motion.stageRevealHold))
      guard let self, !Task.isCancelled, !revealsContents else { return }
      revealsContents = true
      revealIfReady()
    }
  }

  func placeEmergence(on panel: UIView) {
    guard let emergence else { return }
    emergence.place(on: panel, in: self, card: card, isOpen: isUp)
    guard isUp else { return }
    emergence.whenSettled { [weak self] in self?.endEmergence() }
    revealContentsAfterUnfold()
  }
}
