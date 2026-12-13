import CoreGraphics
import Foundation
import SwiftUI
import Testing
@testable import ArdiaDesign

struct SpaceInkTests {
  nonisolated static let customs: [RGB] = [0xFFF59D, 0x00E5FF, 0x0B1A4A, 0xB9F6CA, 0xFFE082].map(RGB.init(hex:))
  nonisolated static let looks: [SpaceLook] = SpacePreset.allCases.map(SpaceLook.init(preset:)) + customs.map(SpaceLook.init(custom:))

  nonisolated static func addressGlass(_ look: SpaceLook, dark: Bool) -> [RGB] {
    let pages = (dark ? [0x000000, 0x1C1C1E, 0x2C2C2E, 0x3A3A3C] : [0xFFFFFF, 0xF2F2F7, 0xE5E5EA]).map(RGB.init(hex:))
    return pages.flatMap { page in look.isNeutral ? [page] : [page, page.mixed(with: look.tint, amount: SpaceInk.glassTintShare).snapped] }
  }

  @Test(arguments: looks, [false, true])
  func `loading line clears 3 to 1 on the address glass over any page`(look: SpaceLook, dark: Bool) {
    let ink = SpaceInk.loadingLine(for: look, dark: dark, incognito: false)
    for glass in Self.addressGlass(look, dark: dark) {
      #expect(ink.contrast(with: glass) >= SpaceInk.Contrast.glyph, "\(ink) on \(glass)")
    }
  }

  @Test(arguments: looks, [false, true])
  func `accent ink reads at 4.5 and glyphs at 3 on every neutral backdrop`(look: SpaceLook, dark: Bool) {
    let accent = SpaceInk.accent(for: look, dark: dark)
    for backdrop in SpaceInk.accentBackdrops(for: look, dark: dark) {
      #expect(accent.ink.contrast(with: backdrop) >= SpaceInk.Contrast.text, "\(accent.ink) on \(backdrop)")
      #expect(accent.glyph.contrast(with: backdrop) >= SpaceInk.Contrast.glyph)
    }
  }

  @Test(arguments: looks, [false, true])
  func `text on the accent fill reads at 4.5`(look: SpaceLook, dark: Bool) {
    let accent = SpaceInk.accent(for: look, dark: dark)
    #expect(accent.onFill.contrast(with: accent.fill) >= SpaceInk.Contrast.text)
  }

  @Test func `presets keep their swatches and plum stays red-led`() {
    #expect(SpacePreset.green.swatch.hexString == "#3EB489")
    #expect(SpacePreset.yellow.swatch.hexString == "#E3AC38")
    #expect(SpaceLook(preset: .plum).tint.hexString == "#B25B6B")
    let fill = SpaceInk.accent(for: SpaceLook(preset: .plum), dark: false).fill
    #expect(fill.red > fill.green && fill.red > fill.blue)
  }

  @Test func `incognito loading line is neutral`() {
    #expect(SpaceInk.loadingLine(for: .defaultLook, dark: false, incognito: true).hexString == "#1C1C1E")
    #expect(SpaceInk.loadingLine(for: .defaultLook, dark: true, incognito: true).hexString == "#F2F2F7")
    #expect(SpaceInk.glassTint(for: .defaultLook, incognito: true) == nil)
    #expect(SpaceInk.glassTint(for: SpaceLook(preset: .neutral), incognito: false) == nil)
  }

  nonisolated static func sweep() -> [RGB] {
    var colors: [RGB] = [0xFFD60A, 0xF7F5F0, 0x000000, 0x39FF14, 0x0A84FF, 0x8E8E93, 0xFFFFFF, 0xFF00FF, 0x0B1026, 0x5C3A1E].map(RGB.init(hex:))
    for hue in stride(from: 0.0, to: 360, by: 15) {
      for (saturation, lightness) in [(1.0, 0.5), (0.6, 0.2), (0.9, 0.85), (0.15, 0.5)] {
        colors.append(HSL(hue: hue / 360, saturation: saturation, lightness: lightness).rgb.snapped)
      }
    }
    return colors
  }

  @Test(arguments: [false, true])
  func `menu accent clears 4.5 on both menu surfaces for every swept Space color`(dark: Bool) {
    for space in Self.sweep() {
      let tint = SpaceInk.menuTint(space: space, dark: dark)
      for surface in dark ? SpaceInk.menuSurfacesDark : SpaceInk.menuSurfacesLight {
        #expect(surface.contrast(with: tint.accent) >= SpaceInk.menuInkContrast, "\(space) gives \(tint.accent) on \(surface)")
      }
    }
  }

  @Test func `menu wash sits in its band and dark is deeper`() {
    for space in Self.sweep() {
      let light = SpaceInk.menuTint(space: space, dark: false)
      let dark = SpaceInk.menuTint(space: space, dark: true)
      #expect(abs(OKLCH(light.wash.rgb).lightness - SpaceInk.menuBandLight.washLightness) < 0.02)
      #expect(abs(OKLCH(dark.wash.rgb).lightness - SpaceInk.menuBandDark.washLightness) < 0.02)
      #expect(OKLCH(light.accent).chroma <= SpaceInk.menuBandLight.accentChroma + 0.01)
      #expect(light.wash.alpha == 0.6 && dark.wash.alpha == 0.65)
    }
    #expect(OKLCH(SpaceInk.menuTint(space: RGB(hex: 0x8E8E93), dark: false).accent).chroma < 0.02)
  }

  @Test func `plus menu is untinted when off or in incognito`() {
    let blue = RGB(hex: 0x0A84FF)
    #expect(SpaceInk.plusMenuSpace(enabled: false, incognito: false, space: blue) == nil)
    #expect(SpaceInk.plusMenuSpace(enabled: true, incognito: true, space: blue) == nil)
    #expect(SpaceInk.plusMenuSpace(enabled: true, incognito: false, space: blue) == blue)
  }

  @Test func `start gradient stops follow the HSL recipe`() throws {
    let look = SpaceLook(preset: .blue)
    let hue = HSL(look.swatch).hue
    let light = SpaceInk.startGradient(for: look, dark: false, incognito: false)
    #expect(light.count == 3)
    let middle = HSL(light[1])
    #expect(abs(middle.lightness - 0.6) < 0.01)
    #expect(abs(middle.saturation - 0.28) < 0.02)
    #expect(abs(middle.hue - hue) < 0.01)
    let dark = SpaceInk.startGradient(for: look, dark: true, incognito: false)
    #expect(abs(HSL(dark[1]).lightness - 0.10) < 0.01)
    let neutral = SpaceInk.startGradient(for: SpaceLook(preset: .neutral), dark: false, incognito: false)
    #expect(neutral.allSatisfy { HSL($0).saturation < 0.07 })
    #expect(SpaceInk.startGradient(for: look, dark: false, incognito: true).map(\.hexString) == ["#232327", "#141416", "#202024"])
  }

  @Test func `start gradient hue wraps below zero`() {
    let red = SpaceLook(custom: RGB(hex: 0xFF0000))
    let first = HSL(SpaceInk.startGradient(for: red, dark: false, incognito: false)[0])
    #expect(first.hue > 0.9)
  }

  @Test func `diagonal matches CSS corner to corner`() {
    #expect(SpaceInk.diagonalAngleDegrees(for: CGSize(width: 100, height: 100)) == 135)
    let square = SpaceInk.diagonalPoints(for: CGSize(width: 100, height: 100))
    #expect(abs(square.start.x) < 1e-9 && abs(square.start.y) < 1e-9)
    #expect(abs(square.end.x - 1) < 1e-9 && abs(square.end.y - 1) < 1e-9)
    let tall = SpaceInk.diagonalPoints(for: CGSize(width: 402, height: 874))
    #expect(abs(tall.start.x + tall.end.x - 1) < 1e-9)
    #expect(abs(tall.start.y + tall.end.y - 1) < 1e-9)
    #expect(SpaceInk.diagonalPoints(for: .zero).start == .top)
  }

  @Test func `color math round trips`() throws {
    for color in Self.sweep() {
      #expect(HSL(color).rgb.snapped == color)
      let oklch = OKLCH(color)
      #expect(oklch.gamutMappedRGB.contrast(with: color) < 1.03)
    }
    #expect(RGB(hexString: "#fff") == .white)
    #expect(RGB(hexString: "zzzzzz") == nil)
    #expect(RGB(hexString: "") == nil)
    #expect(abs(RGB.white.contrast(with: .black) - 21) < 0.01)
  }
}
