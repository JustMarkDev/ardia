#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import Foundation
import SwiftUI
import UIKit

struct SaveOfferLayer: View {
  let tab: WebTab
  let safeTop: CGFloat

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let page = tab.state
    ZStack {
      if let offer = page.saveOffer {
        PasswordSaveBanner(offer: offer) { choice in
          withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation) { tab.answerSave(offer, save: choice ?? false) }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.top, safeTop + Spacing.tight)
        .transition(.opacity.combined(with: .offset(y: -18)))
      }
    }
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: page.saveOffer)
  }
}

struct SummaryLayer: View {
  let tab: WebTab
  let safeTop: CGFloat

  @Environment(AppModel.self) private var model
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let page = tab.state
    ZStack {
      if let summary = page.summary {
        SummaryStage(
          phase: summary, title: page.title, host: page.barHost, isPrivate: page.isPrivate,
          snapshot: page.summarySnapshot, look: model.spaceLook, safeTop: safeTop,
          share: { text in TextShare.present(text) },
          close: { withAnimation(Motion.stage.animation(reduceMotion: reduceMotion)) { tab.closeSummary() } }
        )
        .transition(.opacity.combined(with: .scale(scale: 0.96)))
      }
    }
    .animation(Motion.stage.animation(reduceMotion: reduceMotion), value: page.summary == nil)
  }
}

struct LoginOfferPill: ViewModifier {
  let tab: WebTab
  let bottomPadding: CGFloat

  func body(content: Content) -> some View {
    content.overlay(alignment: .bottom) {
      if let offer = tab.state.loginOffer {
        PasswordFillPill(offer: offer, fill: { tab.fill($0) }, dismiss: { tab.dismissLoginOffer() })
          .padding(.bottom, bottomPadding)
          .transition(.opacity)
      }
    }
  }
}

struct PageHandoff: ViewModifier {
  let page: PageState
  let tabID: String

  func body(content: Content) -> some View {
    let webpage = HandoffRules.webpage(page.shareableURL, isPrivate: page.isPrivate)
    let title = page.title
    content.userActivity(NSUserActivityTypeBrowsingWeb, isActive: webpage != nil) { activity in
      activity.webpageURL = webpage
      activity.title = title
      activity.targetContentIdentifier = tabID
      activity.isEligibleForHandoff = true
      activity.isEligibleForSearch = false
      activity.isEligibleForPrediction = false
      activity.isEligibleForPublicIndexing = false
    }
  }
}

struct MiniPlayerDockReport: ViewModifier {
  let page: PageState
  let presentation: BarPresentation
  let dark: Bool

  @Environment(AppModel.self) private var model

  func body(content: Content) -> some View {
    let dock = MiniPlayerDock(fold: presentation == .folded ? 1 : 0, hidden: presentation == .hidden || page.summary != nil, dark: dark)
    content.onChange(of: dock, initial: true) { _, dock in
      if model.miniPlayerDock != dock { model.miniPlayerDock = dock }
    }
  }
}
#endif
