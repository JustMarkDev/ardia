import CoreGraphics
import Testing
@testable import ArdiaDesign

struct DisplayCornerTests {
  nonisolated struct Expected: Sendable, CustomTestStringConvertible {
    let width: CGFloat
    let height: CGFloat
    let corner: CGFloat
    let edge: CGFloat
    let gap: CGFloat

    var testDescription: String { "\(Int(width)) x \(Int(height))" }
  }

  nonisolated static let rows: [Expected] = [
    Expected(width: 375, height: 667, corner: 0, edge: 16, gap: 16),
    Expected(width: 375, height: 812, corner: 39, edge: 16, gap: 16),
    Expected(width: 414, height: 896, corner: 39, edge: 16, gap: 16),
    Expected(width: 360, height: 780, corner: 44, edge: 20, gap: 12),
    Expected(width: 390, height: 844, corner: 47.33, edge: 20, gap: 12),
    Expected(width: 428, height: 926, corner: 53.33, edge: 20, gap: 12),
    Expected(width: 393, height: 852, corner: 55, edge: 20, gap: 12),
    Expected(width: 430, height: 932, corner: 55, edge: 20, gap: 12),
    Expected(width: 402, height: 874, corner: 62, edge: 20, gap: 12),
    Expected(width: 420, height: 912, corner: 62, edge: 20, gap: 12),
    Expected(width: 440, height: 956, corner: 62, edge: 20, gap: 12),
  ]

  @Test(arguments: rows)
  func `every table row gives the reference corner, edge and gap`(row: Expected) throws {
    let corner = try #require(DisplayCorner.lookup(screen: CGSize(width: row.width, height: row.height)))
    #expect(abs(corner.radius - row.corner) < 0.001)
    let insets = BarInsets(displayCorner: corner)
    #expect(abs(insets.edge - row.edge) < 0.001)
    #expect(insets.gap == row.gap)
  }

  @Test(arguments: rows)
  func `landscape reads the same row`(row: Expected) {
    #expect(DisplayCorner.lookup(screen: CGSize(width: row.height, height: row.width)) == DisplayCorner.lookup(screen: CGSize(width: row.width, height: row.height)))
  }

  @Test func `the table covers every row in the spec`() {
    #expect(DisplayCorner.table.count == Self.rows.count)
  }

  @Test func `unknown, empty and non-finite screens have no corner`() {
    #expect(DisplayCorner.lookup(screen: CGSize(width: 500, height: 900)) == nil)
    #expect(DisplayCorner.lookup(screen: .zero) == nil)
    #expect(DisplayCorner.lookup(screen: CGSize(width: CGFloat.nan, height: 874)) == nil)
    #expect(DisplayCorner.lookup(screen: CGSize(width: CGFloat.infinity, height: 874)) == nil)
  }

  @Test func `an unknown screen falls back to the square inset`() {
    let insets = BarInsets(screen: CGSize(width: 500, height: 900))
    #expect(insets.edge == 16)
    #expect(insets.gap == 16)
    #expect(!insets.isConcentric)
  }

  @Test func `17e model reads 47.33`() {
    #expect(DisplayCorner.resolve(screen: .zero, model: "iPhone17,5")?.radius == 47.33)
  }

  @Test func `on the 17 Pro the bottom inset is independent of the sides`() {
    let insets = BarInsets(screen: CGSize(width: 402, height: 874))
    #expect(insets.sideInset(safeSide: 0) == 20)
    #expect(insets.sideInset(safeSide: 59) == 79)
    #expect(insets.barCenterFromBottom == 39)
    #expect(insets.bottom == 15)
    let withSafeBottom = BarInsets(screen: CGSize(width: 402, height: 874), safeBottom: 34)
    #expect(withSafeBottom.bottom == 28)
    #expect(withSafeBottom.barCenterFromBottom == 52)
  }

  @Test func `concentric radius never goes negative`() {
    #expect(Radius.concentric(outer: 62, inset: 38) == 24)
    #expect(Radius.concentric(outer: 10, inset: 38) == 0)
    #expect(Radius.concentric(outer: .nan, inset: 4) == 0)
    #expect(Radius.concentric(outer: Radius.sheet, inset: Spacing.page) == 22)
  }

  @Test func `toast corner clamps between 16 and 26 and nests by 12`() {
    #expect(ToastTokens.corner(displayCorner: 62, sideInset: 38) == 24)
    #expect(ToastTokens.corner(displayCorner: 0, sideInset: 16) == 16)
    #expect(ToastTokens.corner(displayCorner: 80, sideInset: 16) == 26)
    #expect(ToastTokens.innerCorner(24) == 12)
    #expect(ToastTokens.tileSide == 28)
  }

  @Test func `hit targets extend small visuals to 44`() {
    #expect(HitTarget.outset(forVisual: 30) == 7)
    #expect(HitTarget.outset(forVisual: 48) == 0)
  }

  @Test func `bar glass merge spacing stays below every resting bar gap`() {
    #expect(GlassTokens.barMergeSpacing < BarInsets.concentricGap)
    #expect(GlassTokens.barMergeSpacing < BarInsets.squareInset)
  }
}
