#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DeckCardFace: View {
  let tab: DeckTab
  let thumbnails: TabThumbnails
  let pixelWidth: Int

  @State private var snapshot: CGImage?
  @State private var shown: Bool
  @State private var settled: Bool
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.deckFaceIsStill) private var isStill

  init(tab: DeckTab, thumbnails: TabThumbnails, pixelWidth: Int) {
    self.tab = tab
    self.thumbnails = thumbnails
    self.pixelWidth = pixelWidth
    let cached = tab.isPrivate ? nil : thumbnails.latest(tab.id)
    _snapshot = State(initialValue: cached)
    _shown = State(initialValue: cached != nil)
    _settled = State(initialValue: cached != nil || tab.isPrivate)
  }

  var body: some View {
    ZStack(alignment: .topLeading) {
      if tab.isPrivate {
        IncognitoCardFace(tab: tab)
      } else {
        PlainCardFace.fill
        PlainCardFace(tab: tab)
          .opacity(settled || isStill ? 1 : 0)
      }
      if let snapshot {
        Image(decorative: snapshot, scale: 1)
          .resizable()
          .interpolation(.medium)
          .aspectRatio(contentMode: .fill)
          .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
          .clipped()
          .opacity(shown ? 1 : 0)
      }
    }
    .task(id: tab.id) {
      guard !tab.isPrivate else { return }
      let thumbnails = thumbnails
      let id = tab.id
      let width = pixelWidth
      let image = await thumbnails.load(id, maxPixel: width)
      guard !Task.isCancelled else { return }
      guard let image else {
        if !settled { withAnimation(reduceMotion ? nil : Motion.fade) { settled = true } }
        return
      }
      guard image !== snapshot else { return }
      snapshot = image
      guard !shown else { return }
      withAnimation(reduceMotion ? nil : Motion.fade) { shown = true }
    }
  }
}

extension EnvironmentValues {
  @Entry var deckFaceIsStill = false
}

struct PlainCardFace: View {
  let tab: DeckTab

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.small) {
      Favicon(image: nil, pageURL: tab.url, isPrivate: tab.isPrivate, size: 32)
      Text(tab.displayTitle)
        .textRole(.label)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .lineLimit(4)
      if !tab.host.isEmpty, tab.host != tab.displayTitle {
        Text(tab.host)
          .textRole(.supporting)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(1)
      }
    }
    .padding(.horizontal, Spacing.page)
    .padding(.top, 48)
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .background(PlainCardFace.fill)
  }

  static let fill = SemanticColor.panel.color
}

struct IncognitoCardFace: View {
  let tab: DeckTab

  var body: some View {
    VStack(spacing: Spacing.small) {
      IncognitoEyes(isOpen: true, size: 44)
        .foregroundStyle(.white.opacity(0.85))
      Text(DeckCopy.incognitoTab)
        .textRole(.caption).fontWeight(.semibold)
        .foregroundStyle(.white.opacity(0.85))
      Text(tab.host.isEmpty ? tab.displayTitle : tab.host)
        .textRole(.tiny)
        .foregroundStyle(.white.opacity(0.55))
        .lineLimit(2)
        .multilineTextAlignment(.center)
    }
    .padding(Spacing.page)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(IncognitoColors.cardFill.color)
  }
}
#endif
