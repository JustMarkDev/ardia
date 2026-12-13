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

  @Test func `deck transition pose interpolates frame, corner and scale`() {
    let pose = DeckTransitionPose(pageFrame: CGRect(x: 0, y: 0, width: 400, height: 800), cardFrame: CGRect(x: 100, y: 200, width: 200, height: 400), pageCorner: 62, cardCorner: 20)
    #expect(pose.frame(at: 0) == pose.pageFrame)
    #expect(pose.frame(at: 1) == pose.cardFrame)
    #expect(pose.frame(at: 0.5) == CGRect(x: 50, y: 100, width: 300, height: 600))
    #expect(pose.corner(at: 0.5) == 41)
    #expect(pose.scale(at: 1) == 0.5)
    #expect(pose.frame(at: .nan) == pose.pageFrame)
    #expect(pose.corner(at: 10) == 0)
  }

  @Test func `search anchor ids match the reference morph ids`() {
    #expect(SearchAnchorID.allCases.map(\.rawValue) == ["searchStageAnchor", "searchStagePlus", "searchStageStartPlus", "searchStageDeckPlus"])
    #expect(SearchAnchorID.deckPlus.faceID == "searchStageDeckPlusFace")
  }

  @Test func `glass clarity maps to two choices`() {
    #expect(GlassClarity.allCases.map(\.title) == ["Frosted", "Clear"])
  }
}
