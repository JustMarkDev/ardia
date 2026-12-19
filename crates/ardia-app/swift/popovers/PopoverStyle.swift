import AppKit

struct PopoverInk: Decodable, Equatable {
  let color: NSColor

  init(_ color: NSColor) {
    self.color = color
  }

  init(from decoder: Decoder) throws {
    var components = try decoder.unkeyedContainer()
    color = NSColor(
      srgbRed: try components.decode(CGFloat.self),
      green: try components.decode(CGFloat.self),
      blue: try components.decode(CGFloat.self),
      alpha: try components.decode(CGFloat.self))
  }
}

struct PopoverStyle: Decodable, Equatable {
  let width, inset, rowPadding, rowRadius, iconGap, glyph: CGFloat
  let controlRadius, actionHeight, compactHeight, tileGap: CGFloat
  let settingHeight, settingBadge, downloadHeight, footerHeight, footerRadius, fileIcon, buttonSide, buttonRadius: CGFloat
  let tileFill, tileHover, tilePressed, rowHover, buttonHover, buttonPressed: PopoverInk

  static func fallback(site: Bool) -> Self {
    let pressed = PopoverInk(NSColor.labelColor.withAlphaComponent(0.18))
    return Self(
      width: site ? 288 : 300, inset: 16, rowPadding: 10, rowRadius: 6, iconGap: 10, glyph: 13,
      controlRadius: 8, actionHeight: 34, compactHeight: 32, tileGap: 8,
      settingHeight: 42, settingBadge: 28, downloadHeight: 40, footerHeight: 32, footerRadius: 12, fileIcon: 24, buttonSide: 24, buttonRadius: 3,
      tileFill: PopoverInk(Tint.tonal), tileHover: PopoverInk(Tint.tonalHover), tilePressed: pressed,
      rowHover: PopoverInk(Tint.tonal), buttonHover: PopoverInk(Tint.tonalHover), buttonPressed: pressed)
  }
}
