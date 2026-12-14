import ArdiaDesign
import SwiftUI
import Testing

nonisolated struct SemanticTokenTests {
  @Test func `five corner tiers grow strictly`() {
    let radii = CornerTier.allCases.map(\.radius)
    #expect(radii.count == 5)
    #expect(zip(radii, radii.dropFirst()).allSatisfy { $0 < $1 })
  }

  @Test func `radius names resolve to a corner tier`() {
    #expect(Radius.badge == CornerTier.badge.radius)
    #expect(Radius.control == CornerTier.control.radius)
    #expect(Radius.field == CornerTier.control.radius)
    #expect(Radius.row == CornerTier.control.radius)
    #expect(Radius.card == CornerTier.card.radius)
    #expect(Radius.panel == CornerTier.panel.radius)
    #expect(Radius.sheet == CornerTier.sheet.radius)
    #expect([Radius.control, Radius.card, Radius.panel, Radius.sheet] == [12, 16, 22, 38])
  }

  @Test func `twelve semantic colors with distinct names`() {
    #expect(SemanticColor.allCases.count == 12)
    #expect(Set(SemanticColor.allCases.map(\.title)).count == 12)
  }

  @Test func `contrast check matches the WCAG extremes`() {
    let ratio = ContrastCheck.ratio(ink: RGBA(.black), on: RGBA(.white), over: .white)
    #expect(abs(ratio - 21) < 0.001)
    let same = ContrastCheck.ratio(ink: RGBA(.white, alpha: 0), on: RGBA(.white), over: .black)
    #expect(abs(same - 1) < 0.001)
  }

  @Test(arguments: [ColorScheme.light, .dark])
  func `semantic pairs meet their contrast floor`(scheme: ColorScheme) {
    for pair in SemanticPair.all {
      #expect(pair.passes(scheme: scheme), "\(pair.id) is \(pair.ratio(scheme: scheme)) in \(scheme)")
    }
  }

  @Test func `body text pairs need full AA`() {
    let text = SemanticPair.all.filter { $0.floor == .text }.map(\.id)
    #expect(text == ["primaryText", "secondaryText", "fieldText", "neutralBadge", "accentBadge", "successBadge", "destructiveBadge"])
  }

  @Test(arguments: [ColorScheme.light, .dark])
  func `badge tones meet AA text contrast`(scheme: ColorScheme) {
    for tone in BadgeTone.allCases {
      let ratio = ContrastCheck.ratio(ink: tone.ink, on: tone.fill, over: SemanticColor.panel.scheme, scheme: scheme)
      #expect(ratio >= ContrastFloor.text.rawValue, "\(tone.rawValue) badge is \(ratio) in \(scheme)")
    }
  }

  @Test func `text roles step down and map to Dynamic Type styles`() {
    let sizes = TextRole.allCases.map(\.referenceSize)
    #expect(TextRole.allCases.count == 10)
    #expect(zip(sizes, sizes.dropFirst()).allSatisfy { $0 >= $1 })
    for role in TextRole.allCases {
      #expect(Typography.style(forReferenceSize: role.referenceSize) == role.style, "\(role)")
    }
  }

  @Test func `text role weights follow the desktop scale`() {
    #expect(TextRole.hero.weight == .bold)
    #expect(TextRole.label.weight == .semibold)
    #expect(TextRole.body.weight == .regular)
    #expect(TextRole.tiny.weight == .medium)
    #expect(TextRole.badge.weight == .semibold)
    #expect(TextRole.label.style == TextRole.body.style)
  }

  @Test func `idle buttons show their label and accept taps`() {
    let idle = LoadingPresentation(isLoading: false, reduceMotion: false)
    #expect(idle == .idle)
    #expect(idle.indicator == .none)
    #expect(idle.labelOpacity == 1)
    #expect(!idle.blocksActivation)
    #expect(idle.chromeOpacity(isEnabled: true) == 1)
    #expect(idle.chromeOpacity(isEnabled: false) == LoadingPresentation.disabledOpacity)
  }

  @Test func `loading keeps chrome, hides the label and blocks taps`() {
    let loading = LoadingPresentation(isLoading: true, reduceMotion: false)
    #expect(loading.indicator == .spinner)
    #expect(loading.labelOpacity == 0)
    #expect(loading.blocksActivation)
    #expect(loading.chromeOpacity(isEnabled: false) == 1)
  }

  @Test func `loading under Reduce Motion shows a still indicator`() {
    let still = LoadingPresentation(isLoading: true, reduceMotion: true)
    #expect(still.indicator == .still)
    #expect(still.blocksActivation)
  }

  @Test func `button kinds use semantic fills`() {
    #expect(ButtonKind.primary.fill == SemanticColor.accent.scheme)
    #expect(ButtonKind.destructive.fill == SemanticColor.destructive.scheme)
    #expect(ButtonKind.secondary.fill == SemanticColor.rest.scheme)
    #expect(ButtonKind.borderless.fill == nil)
    #expect(ButtonKind.borderless.ink == SemanticColor.accent.scheme)
  }
}
