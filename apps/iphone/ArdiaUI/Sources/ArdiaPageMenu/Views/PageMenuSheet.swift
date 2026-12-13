#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

enum PageMenuPage: Hashable {
  case site
}

struct PageMenuSheet: View {
  let source: any PageMenuSource
  @Environment(AppModel.self) private var model
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @State private var path: [PageMenuPage]
  @State private var height: CGFloat? = PageMenuHeight.last
  @State private var detent: PresentationDetent = .medium
  @State private var pending: PageMenuAction?
  @State private var feedback: String?
  @State private var feedbackTask: Task<Void, Never>?
  @State private var confirmingTranslate = false
  @State private var heldBlockers: Bool?

  init(source: any PageMenuSource, startsOnSite: Bool) {
    self.source = source
    _path = State(initialValue: startsOnSite ? [.site] : [])
  }

  var body: some View {
    NavigationStack(path: $path) {
      content
        .toolbar(.hidden, for: .navigationBar)
        .navigationDestination(for: PageMenuPage.self) { _ in
          if let facts = source.facts {
            SiteSettingsPage(facts: facts, perform: run)
          }
        }
    }
    .presentationDetents(detents, selection: $detent)
    .presentationDragIndicator(path.isEmpty ? .hidden : .visible)
    .onAppear { detent = height.map(PresentationDetent.height) ?? .medium }
    .onChange(of: height) { _, new in
      if let new { detent = .height(new) }
    }
    .confirmationDialog(String(localized: "Translate with Google?"), isPresented: $confirmingTranslate, titleVisibility: .visible) {
      Button(String(localized: "Translate")) { run(.translate) }
    } message: {
      Text("Google will see this page’s address.")
    }
    .onDisappear {
      feedbackTask?.cancel()
      if let pending { source.perform(pending) }
    }
  }

  private var detents: Set<PresentationDetent> {
    guard let height else { return [.medium, .large] }
    return path.isEmpty ? [.height(height)] : [.height(height), .large]
  }

  @ViewBuilder
  private var content: some View {
    if let facts = source.facts {
      ScrollView {
        menu(facts)
          .padding(PageMenuLayout.padding)
          .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { measured in
            let rounded = (measured - Self.windowBottomInset()).rounded(.up)
            PageMenuHeight.last = rounded
            if height != rounded { height = rounded }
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
    let groups = PageMenuLayout.groups(for: shown(facts))
    return VStack(spacing: PageMenuLayout.spacing) {
      NavCapsule(facts: facts, feedback: feedback, run: run)
      PageMenuTiles(isEnabled: facts.isWebPage, isPrivate: facts.isPrivate, run: tile)
      ForEach(Array(groups.enumerated()), id: \.offset) { index, rows in
        MenuGroup(rows: rows, isLast: index == groups.count - 1, run: run, confirmTranslate: { translate(facts) }, openSite: { path.append(.site) })
      }
    }
  }

  static func windowBottomInset() -> CGFloat {
    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    return scene?.keyWindow?.safeAreaInsets.bottom ?? 0
  }

  private func shown(_ facts: PageMenuFacts) -> PageMenuFacts {
    var facts = facts
    if let heldBlockers { facts.blockersOn = heldBlockers }
    return facts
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
    if case .setBlockers(let on) = action { heldBlockers = on }
    if case .togglePin = action, let facts = source.facts {
      if PageMenuLayout.pinNeedsSync(facts) {
        source.perform(action)
        model.send(.dismissSheet)
        return
      }
      show(PageMenuLayout.pinFeedback(wasPinned: PageMenuLayout.isPinned(facts)))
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
