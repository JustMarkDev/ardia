#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

struct PageMenuSheet: View {
  let source: any PageMenuSource
  let openSite: (PageMenuSite) -> Void
  @Environment(AppModel.self) private var model
  @State private var height: CGFloat?
  @State private var pending: PageMenuAction?
  @State private var feedback: String?
  @State private var feedbackTask: Task<Void, Never>?

  var body: some View {
    content
      .background { Color(.systemGroupedBackground).ignoresSafeArea() }
      .presentationDetents([height.map(PresentationDetent.height) ?? .medium])
      .presentationDragIndicator(.hidden)
      .task { await source.refresh() }
      .onDisappear {
        feedbackTask?.cancel()
        if let pending { source.perform(pending) }
      }
  }

  @ViewBuilder
  private var content: some View {
    if let facts = source.facts {
      ScrollView {
        menu(facts)
          .padding(PageMenuLayout.padding)
          .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { measured in
            let rounded = (measured - Self.windowBottomInset()).rounded(.up)
            guard rounded > 0 else { return }
            if height.map({ abs($0 - rounded) > 1 }) ?? true { height = rounded }
          }
      }
      .scrollBounceBehavior(.basedOnSize)
      .ignoresSafeArea(edges: .bottom)
    } else {
      ContentUnavailableView(String(localized: "No Page"), systemImage: "safari")
    }
  }

  private func menu(_ facts: PageMenuFacts) -> some View {
    let groups = PageMenuLayout.groups(for: facts)
    return VStack(spacing: PageMenuLayout.spacing) {
      NavCapsule(facts: facts, feedback: feedback, run: run)
      PageMenuTiles(isEnabled: facts.isWebPage, isPrivate: facts.isPrivate, run: tile)
      ForEach(Array(groups.enumerated()), id: \.offset) { index, rows in
        MenuGroup(rows: rows, isLast: index == groups.count - 1, run: run) {
          if let site = facts.currentSite { openSite(site) }
        }
      }
    }
  }

  static func windowBottomInset() -> CGFloat {
    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    return scene?.keyWindow?.safeAreaInsets.bottom ?? 0
  }

  private func tile(_ tile: PageMenuTile) {
    switch tile {
    case .reader: run(.reader)
    case .find: run(.find)
    case .share: run(.share)
    case .copyLink:
      run(.copyLink)
      show(PageMenuLayout.copiedFeedback)
    }
  }

  private func run(_ action: PageMenuAction) {
    if case .togglePin = action, let facts = source.facts {
      if PageMenuLayout.pinNeedsSync(facts) {
        source.perform(action)
        model.send(.dismissSheet)
        return
      }
      show(PageMenuLayout.pinFeedback(wasPinned: PageMenuLayout.isPinned(facts)))
    }
    if case .toggleReadingList = action, let facts = source.facts {
      show(PageMenuLayout.readingListFeedback(wasSaved: PageMenuLayout.isSavedForLater(facts)))
    }
    guard PageMenuLayout.closesMenu(action) else {
      source.perform(action)
      return
    }
    if PageMenuLayout.runsAfterDismissal(action) {
      pending = action
    } else {
      source.perform(action)
    }
    model.send(.dismissSheet)
  }

  private func show(_ text: String) {
    feedbackTask?.cancel()
    withAnimation(Motion.fade) { feedback = text }
    feedbackTask = Task {
      try? await Task.sleep(for: PageMenuLayout.feedbackDuration)
      guard !Task.isCancelled else { return }
      withAnimation(Motion.fade) { feedback = nil }
    }
  }
}
#endif
