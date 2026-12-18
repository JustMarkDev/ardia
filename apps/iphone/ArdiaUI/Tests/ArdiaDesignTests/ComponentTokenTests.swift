import CoreGraphics
import SwiftUI
import Testing
@testable import ArdiaDesign

struct ComponentTokenTests {
  @Test func `monogram host, letter and tint follow the reference`() {
    #expect(Monogram.host(of: "https://www.GitHub.com/ardia") == "github.com")
    #expect(Monogram.host(of: "https://user:pw@Example.org:8080/x") == "example.org")
    #expect(Monogram.host(of: "http://[::1]:80/") == "[::1]")
    #expect(Monogram.host(of: "not a url") == nil)
    #expect(Monogram.host(of: nil) == nil)
    #expect(Monogram.letter(of: "github.com") == "G")
    #expect(Monogram.letter(of: "-.-") == nil)
    #expect(Monogram.hash("a") == 177_670)
    #expect(Monogram.tint(of: nil) == RGB(hex: 0x8E8E93))
    #expect(Monogram(pageURL: "https://github.com").colors.count == 2)
  }

  @Test(arguments: PressKind.allCases)
  func `every press style responds when pressed and rests when released`(kind: PressKind) {
    let rest = kind.visual(pressed: false, reduceMotion: false)
    #expect(rest.opacity == 1 && rest.scale == 1 && !rest.highlightsRow)
    for reduceMotion in [false, true] {
      #expect(kind.visual(pressed: true, reduceMotion: reduceMotion) != rest)
    }
  }

  @Test func `pressed visuals match the spec`() {
    #expect(PressKind.glyphOnGlass.visual(pressed: true, reduceMotion: false) == .init(opacity: 1, scale: 0.94, highlightsRow: false))
    #expect(PressKind.filled.visual(pressed: true, reduceMotion: false) == .init(opacity: 1, scale: 0.97, highlightsRow: false))
    #expect(PressKind.row.visual(pressed: true, reduceMotion: false).highlightsRow)
  }

  @Test(arguments: PressKind.allCases)
  func `reduce motion swaps the press scale for a fade`(kind: PressKind) {
    let moving = kind.visual(pressed: true, reduceMotion: false)
    let reduced = kind.visual(pressed: true, reduceMotion: true)
    #expect(reduced.scale == 1)
    #expect(moving.scale == 1 ? reduced == moving : reduced.opacity <= 0.7)
  }

  @Test func `fixed fonts cap at 1.35`() {
    #expect(FixedFont.barHost.scaledSize(fontScale: 1) == 15)
    #expect(FixedFont.barHost.scaledSize(fontScale: 3) == 20.25)
    #expect(FixedFont.searchField.scaledSize(fontScale: 1.2) == 24)
    #expect(abs(SettingsIconTile.side(base: 29, scale: 3) - 46.4) < 1e-9)
    #expect(Typography.fontScale(for: .large) == 1)
    #expect(Typography.style(forReferenceSize: 13) == .footnote)
    #expect(Typography.style(forReferenceSize: 14) == nil)
  }

  @Test func `deck transition pose keeps the card corner while interpolating frame and scale`() {
    let pose = DeckTransitionPose(pageFrame: CGRect(x: 0, y: 0, width: 400, height: 800), cardFrame: CGRect(x: 100, y: 200, width: 200, height: 400), pageCorner: 62, cardCorner: 20)
    #expect(pose.frame(at: 0) == pose.pageFrame)
    #expect(pose.frame(at: 1) == pose.cardFrame)
    #expect(pose.frame(at: 0.5) == CGRect(x: 50, y: 100, width: 300, height: 600))
    #expect(pose.corner(at: 0.5) == pose.cardCorner)
    #expect(pose.scale(at: 1) == 0.5)
    #expect(pose.frame(at: .nan) == pose.pageFrame)
    #expect(pose.corner(at: 10) == pose.cardCorner)
  }

  @Test func `search anchor ids match the reference morph ids`() {
    #expect(SearchAnchorID.allCases.map(\.rawValue) == ["searchStageAnchor", "searchStagePlus", "searchStageStartPlus", "searchStageDeckPlus"])
    #expect(SearchAnchorID.deckPlus.faceID == "searchStageDeckPlusFace")
  }

  @Test func `glass clarity is a continuous value in hundredths`() {
    #expect(GlassClarity(0.333).value == 0.33)
    #expect(GlassClarity(0.37).value == 0.37)
    #expect(GlassClarity(-2).value == 0)
    #expect(GlassClarity(7).value == 1)
    #expect(GlassClarity(.nan) == .standard)
    #expect(GlassClarity(.infinity) == .standard)
    #expect(GlassClarity(0.5).isStandard)
    #expect(!GlassClarity(0.49).isStandard)
  }

  @Test func `glass clarity names its ends and standard and shows percent between`() {
    let english = Locale(identifier: "en_US")
    #expect(GlassClarity(0).title(locale: english) == "Frosted")
    #expect(GlassClarity(0.5).title(locale: english) == "Standard")
    #expect(GlassClarity(1).title(locale: english) == "Clear")
    #expect(GlassClarity(0.37).title(locale: english) == "37%")
    #expect(GlassClarity(0.004).title(locale: english) == "Frosted")
    #expect(GlassClarity(0.996).title(locale: english) == "Clear")
  }

  @Test func `glass clarity steps by a tenth for VoiceOver and stops at the ends`() {
    #expect(GlassClarity(0.5).stepped(true).value == 0.6)
    #expect(GlassClarity(0.5).stepped(false).value == 0.4)
    #expect(GlassClarity(0.95).stepped(true) == .clear)
    #expect(GlassClarity(0.05).stepped(false) == .frosted)
  }

  @Test func `standard clarity uses regular glass without a frost veil`() {
    #expect(GlassClarity.standard.glass == .regular)
    #expect(GlassClarity.standard.veil == 0)
    #expect(GlassClarity.frosted.glass == .regular)
    #expect(GlassClarity.clear.glass == .clear)
    #expect(GlassClarity.clear.veil == 0)
    #expect(GlassClarity(0.51).glass == .clear)
  }

  @Test func `glass shade peaks at Standard and leaves both endpoints and Reduce Transparency alone`() {
    for dark in [false, true] {
      let shades = (0...100).map { GlassClarity(Double($0) / 100).shadeOpacity(dark: dark, reduceTransparency: false) }
      #expect(shades[0] == 0)
      #expect(shades[50] == (dark ? 0.28 : 0.08))
      #expect(shades[100] == 0)
      #expect((0..<50).allSatisfy { shades[$0] < shades[$0 + 1] })
      #expect((50..<100).allSatisfy { shades[$0] > shades[$0 + 1] })
      #expect(GlassClarity.standard.shadeOpacity(dark: dark, reduceTransparency: true) == 0)
    }
  }

  @Test func `frost thins steadily from Frosted to Standard and from just past Standard to Clear`() {
    let frostedSide = (0...50).map { GlassClarity(Double($0) / 100).veil }
    let clearSide = (51...100).map { GlassClarity(Double($0) / 100).veil }
    #expect(zip(frostedSide, frostedSide.dropFirst()).allSatisfy { $0 > $1 })
    #expect(zip(clearSide, clearSide.dropFirst()).allSatisfy { $0 > $1 })
    #expect(GlassClarity.frosted.veil > GlassClarity(0.51).veil)
  }

  @Test func `default glass tokens keep the system's regular glass`() {
    #expect(GlassTokens.glass(interactive: false, tint: nil, incognito: false) == GlassTokens.glass(clarity: .standard, interactive: false, tint: nil, incognito: false))
  }

  @Test func `chrome glass follows the stored clarity`() {
    #expect(GlassTokens.glass(clarity: .clear, interactive: false, tint: nil, incognito: false) == Glass.clear.interactive(false))
    #expect(GlassTokens.glass(clarity: GlassClarity(0.8), interactive: true, tint: nil, incognito: true) == Glass.clear.tint(GlassTokens.incognitoClearTint.color).interactive(true))
    #expect(GlassTokens.glass(clarity: .frosted, interactive: true, tint: nil, incognito: true) == Glass.regular.interactive(true))
    #expect(GlassTokens.glass(clarity: .frosted, interactive: true, tint: nil, incognito: false) == Glass.regular.interactive(true))
    #expect(EnvironmentValues().glassClarity == .standard)
  }

  @Test func `Reduce Transparency draws chrome at standard clarity with no veil`() {
    for stored in [0, 0.25, 0.5, 0.8, 1.0] {
      #expect(GlassClarity(stored).chrome(reduceTransparency: true) == .standard)
      #expect(GlassClarity(stored).chrome(reduceTransparency: true).veil == 0)
      #expect(GlassClarity(stored).chrome(reduceTransparency: false) == GlassClarity(stored))
    }
  }
}
