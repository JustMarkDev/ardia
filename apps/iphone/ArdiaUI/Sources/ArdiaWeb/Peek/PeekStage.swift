#if canImport(UIKit) && canImport(WebKit)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

public struct PeekStage: View {
  let peek: PagePeek
  let session: WebSession
  let region: CGRect
  let card: CGRect
  let corner: CGFloat
  let tabCorner: CGFloat
  let tabTopInset: CGFloat
  let tabBottomInset: CGFloat

  @Environment(AppModel.self) private var model
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorScheme) private var scheme
  @State private var phase = PeekPhase.arriving
  @State private var drag: CGFloat = 0

  public init(
    peek: PagePeek, session: WebSession, region: CGRect, card: CGRect, corner: CGFloat, tabCorner: CGFloat, tabTopInset: CGFloat,
    tabBottomInset: CGFloat
  ) {
    self.peek = peek
    self.session = session
    self.region = region
    self.card = card
    self.corner = corner
    self.tabCorner = tabCorner
    self.tabTopInset = tabTopInset
    self.tabBottomInset = tabBottomInset
  }

  public var body: some View {
    let page = peek.tab.state
    let expanding = phase == .expanding
    let frame = expanding ? region : card
    let followed = phase == .resting ? PeekMetrics.follow(drag, height: card.height) : 0
    ZStack(alignment: .topLeading) {
      Button(action: close) {
        PeekInk.scrim
          .opacity(scrimOpacity(followed: followed))
          .frame(width: max(region.width, 0), height: max(region.height, 0))
          .contentShape(.rect)
      }
      .buttonStyle(PeekScrimStyle())
      .position(x: region.midX, y: region.midY)
      .accessibilityLabel(String(localized: "Close Peek"))
      .accessibilityHidden(true)
      cardBody(page: page, expanding: expanding)
        .frame(width: max(frame.width, 0), height: max(frame.height, 0))
        .clipShape(.rect(cornerRadius: expanding ? tabCorner : corner, style: .continuous))
        .background {
          RoundedRectangle(cornerRadius: expanding ? tabCorner : corner, style: .continuous)
            .fill(Color(uiColor: .systemBackground))
            .shadow(color: PeekInk.shadow(dark: scheme == .dark || peek.isPrivate), radius: PeekInk.shadowRadius, y: PeekInk.shadowDrop)
            .opacity(expanding ? 0 : 1)
        }
        .scaleEffect(cardScale, anchor: .center)
        .opacity(cardOpacity)
        .offset(y: cardLift + followed)
        .position(x: frame.midX, y: frame.midY)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, close)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .incognitoGlassScheme(peek.isPrivate)
    .modifier(PageRequestPresenter(page: page))
    .onAppear(perform: arrive)
    .onChange(of: model.shell.search != nil) { _, searching in
      if searching { session.closePeek() }
    }
  }

  private func cardBody(page: PageState, expanding: Bool) -> some View {
    VStack(spacing: 0) {
      header(page: page)
        .frame(height: expanding ? 0 : PeekMetrics.headerHeight)
        .opacity(expanding ? 0 : 1)
        .clipped()
      ZStack {
        Color(uiColor: .systemBackground)
        if peek.tab.webView != nil {
          WebPageView(tab: peek.tab, topInset: expanding ? tabTopInset : 0, bottomInset: expanding ? tabBottomInset : 0)
        }
        if let failure = page.failure {
          PageFailureView(failure: failure, isRetrying: page.isRetrying, retry: { peek.tab.reload() }, visitAnyway: { peek.tab.visitDespiteCertificate() })
            .background(Color(uiColor: .systemBackground))
        }
        if let offer = page.saveOffer {
          PasswordSaveBanner(offer: offer) { choice in
            withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation) { peek.tab.answerSave(offer, save: choice ?? false) }
          }
          .frame(maxHeight: .infinity, alignment: .top)
          .padding(.top, Spacing.tight)
          .transition(.opacity.combined(with: .offset(y: -18)))
        }
      }
      .overlay(alignment: .bottom) {
        if let offer = page.loginOffer {
          PasswordFillPill(offer: offer, fill: { peek.tab.fill($0) }, dismiss: { peek.tab.dismissLoginOffer() })
            .padding(.bottom, Spacing.small)
            .transition(.opacity)
        }
      }
      .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: page.saveOffer)
    }
  }

  private func header(page: PageState) -> some View {
    HStack(spacing: Spacing.tight) {
      Button(action: close) {
        Image(systemName: "xmark").textRole(.label).frame(width: HitTarget.minimum, height: HitTarget.minimum)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .clarityGlass(.regular.interactive(), in: .circle)
      .accessibilityLabel(String(localized: "Close Peek"))
      HStack(spacing: Spacing.hairline) {
        if peek.isPrivate {
          IncognitoEyes(isOpen: true, size: IncognitoEyes.Size.searchToggle)
            .accessibilityHidden(true)
        }
        if page.shownSecurity.isNotSecure {
          Image(systemName: "exclamationmark.triangle.fill").textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
            .accessibilityHidden(true)
        }
        Text(page.barHost.isEmpty ? String(localized: "Peek") : page.barHost)
          .textRole(.label)
          .lineLimit(1)
          .truncationMode(.middle)
      }
      .frame(maxWidth: .infinity)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(page.spokenAddress)
      .accessibilityAddTraits(.isHeader)
      Button(action: expand) {
        Image(systemName: "arrow.up.left.and.arrow.down.right").textRole(.label)
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .clarityGlass(.regular.interactive(), in: .circle)
      .accessibilityLabel(peek.isPrivate ? String(localized: "Open as Incognito Tab") : String(localized: "Open as Tab"))
    }
    .padding(.horizontal, Spacing.tight)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(Color(uiColor: .secondarySystemBackground))
    .environment(\.colorScheme, peek.isPrivate ? .dark : scheme)
    .overlay(alignment: .bottom) {
      if page.isLoading {
        ProgressView(value: min(max(page.progress, 0), 1))
          .progressViewStyle(.linear)
          .accessibilityHidden(true)
      }
    }
    .contentShape(.rect)
    .gesture(
      DragGesture(minimumDistance: Motion.pressSlop)
        .onChanged { value in
          guard phase == .resting else { return }
          drag = value.translation.height
        }
        .onEnded { value in
          guard phase == .resting else { return }
          if PeekMetrics.dismisses(translation: value.translation.height, velocity: value.velocity.height) {
            close()
          } else {
            withAnimation(Motion.snap.animation(reduceMotion: reduceMotion)) { drag = 0 }
          }
        }
    )
  }

  private var cardScale: CGFloat {
    switch phase {
    case .arriving, .leaving: reduceMotion ? 1 : PeekMetrics.restScale
    case .resting, .expanding: 1
    }
  }

  private var cardOpacity: Double {
    switch phase {
    case .arriving, .leaving: 0
    case .resting, .expanding: 1
    }
  }

  private var cardLift: CGFloat {
    switch phase {
    case .arriving: reduceMotion ? 0 : PeekMetrics.restLift
    case .leaving: reduceMotion ? 0 : PeekMetrics.restLift + max(drag, 0)
    case .resting, .expanding: 0
    }
  }

  private func scrimOpacity(followed: CGFloat) -> Double {
    switch phase {
    case .arriving, .leaving, .expanding: 0
    case .resting: PeekMetrics.scrim(dragged: followed, height: card.height)
    }
  }

  private func arrive() {
    guard phase == .arriving else { return }
    withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { phase = .resting }
    UIAccessibility.post(notification: .screenChanged, argument: nil)
  }

  private func close() {
    guard phase == .resting || phase == .arriving else { return }
    let id = peek.id
    withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation, completionCriteria: .logicallyComplete) {
      phase = .leaving
    } completion: {
      if session.peek?.id == id { session.closePeek() }
    }
  }

  private func expand() {
    guard phase == .resting else { return }
    let id = peek.id
    drag = 0
    withAnimation(Motion.handoff.animation(reduceMotion: reduceMotion), completionCriteria: .logicallyComplete) {
      phase = .expanding
    } completion: {
      guard session.peek?.id == id, !session.openPeekAsTab() else { return }
      withAnimation(Motion.layout.animation(reduceMotion: reduceMotion)) { phase = .resting }
    }
  }
}

enum PeekPhase: Hashable {
  case arriving
  case resting
  case leaving
  case expanding
}

private struct PeekScrimStyle: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
  }
}
#endif
