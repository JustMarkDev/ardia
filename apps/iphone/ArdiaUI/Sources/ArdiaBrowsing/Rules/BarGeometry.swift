import ArdiaDesign
import CoreGraphics

nonisolated public struct BarGeometry: Hashable, Sendable {
  public static let pillHeight: CGFloat = 30
  public static let pillMaxWidth: CGFloat = 240
  public static let pillHitHeight: CGFloat = 44
  public static let foldScale: CGFloat = 0.62
  public static let pageSlotAboveBar: CGFloat = 12
  public static let besideWidth: CGFloat = 64
  public static let besideGap: CGFloat = 8

  public let screen: CGSize
  public let insets: BarInsets
  public let safeLeading: CGFloat
  public let safeTrailing: CGFloat
  public let control: CGFloat

  public init(screen: CGSize, safeLeading: CGFloat = 0, safeTrailing: CGFloat = 0, safeBottom: CGFloat = 0, model: String? = nil, fontScale: CGFloat = 1) {
    self.screen = screen
    insets = BarInsets(screen: screen, safeBottom: safeBottom, model: model)
    self.safeLeading = safeLeading
    self.safeTrailing = safeTrailing
    control = Self.control(fontScale: fontScale)
  }

  public static let textGrowthShare: CGFloat = 0.6

  public static func control(fontScale: CGFloat) -> CGFloat {
    let scale = min(max(fontScale, 1), DynamicTypeCap.chrome)
    return (BarInsets.control * (1 + (scale - 1) * textGrowthShare)).rounded()
  }

  public var gap: CGFloat { insets.gap }
  public var leadingInset: CGFloat { insets.sideInset(safeSide: safeLeading) }
  public var trailingInset: CGFloat { insets.sideInset(safeSide: safeTrailing) }
  public var centerY: CGFloat { screen.height - insets.bottom - control / 2 }

  public var row: CGRect {
    CGRect(
      x: leadingInset,
      y: screen.height - insets.bottom - control,
      width: max(screen.width - leadingInset - trailingInset, control * 3 + gap * 2),
      height: control
    )
  }

  public var plusButton: CGRect { CGRect(x: row.maxX - control, y: row.minY, width: control, height: control) }

  public var tabsButton: CGRect { plusButton }

  public static let navSlotMinWidth: CGFloat = 44

  public var navSlot: CGFloat { max(Self.navSlotMinWidth, control - 4) }

  public func navButton(forward: Bool) -> CGRect {
    let width = forward ? navSlot * 2 : control
    return CGRect(x: row.minX, y: row.minY, width: width, height: control)
  }

  public func address(forward: Bool) -> CGRect {
    let nav = navButton(forward: forward)
    return CGRect(x: nav.maxX + gap, y: row.minY, width: max(plusButton.minX - gap - nav.maxX - gap, 0), height: control)
  }

  public var address: CGRect { address(forward: false) }

  public func pill(width contentWidth: CGFloat, shift: CGFloat = 0) -> CGRect {
    let width = min(max(contentWidth, Self.pillHeight), Self.pillMaxWidth)
    return CGRect(x: (screen.width - width) / 2 + shift, y: screen.height - insets.bottom - Self.pillHeight, width: width, height: Self.pillHeight)
  }

  public static func pillShift(besideShowing: Bool) -> CGFloat {
    besideShowing ? -(besideWidth + besideGap) / 2 : 0
  }

  public func beside(pillWidth: CGFloat) -> CGRect {
    let pill = pill(width: pillWidth, shift: Self.pillShift(besideShowing: true))
    return CGRect(x: pill.maxX + Self.besideGap, y: pill.minY, width: Self.besideWidth, height: Self.pillHeight)
  }

  public var sideSlide: CGFloat { control + gap }

  public var barTop: CGFloat { row.minY }

  public var toastAnchorBottom: CGFloat { insets.bottom + control }

  public var pageBottomSlot: CGFloat { insets.barTopFromBottom + Self.pageSlotAboveBar }

  public var foldedPageBottomSlot: CGFloat { insets.bottom + Self.pillHeight + Spacing.tight }
}
