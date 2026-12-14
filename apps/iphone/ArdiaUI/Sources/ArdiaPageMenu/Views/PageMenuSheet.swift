#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

struct PageMenuSheet: View {
  let source: any PageMenuSource
  @Environment(AppModel.self) private var model
  @Environment(\.screenLayout) private var layout
  @State private var height: CGFloat? = PageMenuHeight.last
  @State private var detent: PresentationDetent
  @State private var pending: PageMenuAction?
  @State private var feedback: String?
  @State private var feedbackTask: Task<Void, Never>?
  @State private var confirmingTranslate = false

  init(source: any PageMenuSource) {
    self.source = source
    _detent = State(initialValue: PageMenuHeight.last.map(PresentationDetent.height) ?? .medium)
  }

  var body: some View {
    content
      .presentationDetents(detents, selection: $detent)
      .presentationDragIndicator(.hidden)
      .onChange(of: height) { _, new in
        if let new { detent = .height(new) }
      }
      .confirmationDialog(String(localized: "Translate with Google?"), isPresented: $confirmingTranslate, titleVisibility: .visible) {
        Button(String(localized: "Translate")) { run(.translate) }
      } message: {
        Text("Google will see this page’s address.")
      }
      .task { await source.refresh() }
      .onDisappear {
        feedbackTask?.cancel()
        if let pending { source.perform(pending) }
      }
  }

  private var detents: Set<PresentationDetent> {
    guard let height else { return [.medium] }
    return [.height(height)]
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
            PageMenuHeight.last = rounded
            if height.map({ abs($0 - rounded) > 1 }) ?? true { height = rounded }
          }
      }
      .scrollBounceBehavior(.basedOnSize)
      .background(Color(.systemGroupedBackground))
      .ignoresSafeArea(edges: .bottom)
    } else {
      ContentUnavailableView(String(localized: "No Page"), systemImage: "safari")
        .background(Color(.systemGroupedBackground))
    }
  }

  private func menu(_ facts: PageMenuFacts) -> some View {
    let groups = PageMenuLayout.groups(for: PageMenuLayout.fitting(facts, isDuo: layout.isDuo))
    return VStack(spacing: PageMenuLayout.spacing) {
      NavCapsule(facts: facts, feedback: feedback, run: run)
      PageMenuTiles(isEnabled: facts.isWebPage, isPrivate: facts.isPrivate, run: tile)
      ForEach(Array(groups.enumerated()), id: \.offset) { index, rows in
        MenuGroup(rows: rows, isLast: index == groups.count - 1, run: run, confirmTranslate: { translate(facts) }, openSite: { run(.allSiteSettings) })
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

  private func translate(_ facts: PageMenuFacts) {
    if facts.translateAsks {
      confirmingTranslate = true
    } else {
      run(.translate)
    }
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
