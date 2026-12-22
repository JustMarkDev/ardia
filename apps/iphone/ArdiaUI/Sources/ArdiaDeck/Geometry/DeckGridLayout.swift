import CoreGraphics

nonisolated public struct DeckGridLayout: Hashable, Sendable {
  public static let columnMin: CGFloat = 150
  public static let columnMax: CGFloat = 260
  public static let columnSpacing: CGFloat = 24
  public static let edge: CGFloat = 24
  public static let rowSpacing: CGFloat = 11
  public static let topPadding: CGFloat = 7
  public static let topFade: CGFloat = 14
  public static let headerRow: CGFloat = 44
  public static let belowHeader: CGFloat = 1
  public static let closePlate: CGFloat = 24
  public static let closeGlyph: CGFloat = 13.2
  public static let closeInsetLeast: CGFloat = 18
  public static let selectedEdge: CGFloat = 2.5
  public static let topInset: CGFloat = 56
  public static let bottomAboveBar: CGFloat = 48
  public static let headerFade: CGFloat = 20
  public static let swipeActivation: CGFloat = 14
  public static let swipeVerticalFail: CGFloat = 10
  public static let swipeCloseVelocity: CGFloat = 500
  public static let swipeKeepVelocity: CGFloat = -250
  public static let swipeFadeFloor: CGFloat = 0.35
  public static let autoScrollEdge: CGFloat = 72

  public let columns: Int
  public let columnWidth: CGFloat
  public let faceHeight: CGFloat
  public let corner: CGFloat
  public let closeCenterInset: CGFloat
  public let side: CGFloat
  public let top: CGFloat
  public let bottom: CGFloat

  public init(geometry g: DeckGeometry) {
    let available = g.width - 2 * (g.safeSide + Self.edge)
    columns = max(1, Int(((available + Self.columnSpacing) / (Self.columnMin + Self.columnSpacing)).rounded(.down)))
    columnWidth = min(Self.columnMax, max(0, (available - Self.columnSpacing * CGFloat(columns - 1)) / CGFloat(columns)))
    faceHeight = columnWidth * g.height / g.width
    corner = g.cardCorner
    closeCenterInset = max(g.screenCorner - Self.edge, Self.closeInsetLeast)
    side = g.safeSide + Self.edge
    top = g.safeTop + Self.topInset
    bottom = g.height - g.barCenterY + Self.bottomAboveBar
  }

  public var cellHeight: CGFloat { Self.headerRow + Self.belowHeader + faceHeight }

  public func row(of index: Int) -> Int { max(index, 0) / max(columns, 1) }

  public func rows(count: Int) -> Int { count > 0 ? row(of: count - 1) + 1 : 0 }

  public func slot(at point: CGPoint, count: Int) -> Int? {
    guard count > 0, point.y >= 0 else { return nil }
    let rowHeight = cellHeight + Self.rowSpacing
    let row = Int(((point.y - Self.topPadding) / rowHeight).rounded(.down))
    let x = point.x - side
    let columnStep = columnWidth + Self.columnSpacing
    let column = min(max(Int((x / columnStep).rounded(.down)), 0), columns - 1)
    return min(max(row, 0) * columns + column, count - 1)
  }

  public struct Slot: Hashable, Sendable {
    public let index: Int
    public let center: CGPoint
  }

  public func faceFrame(at index: Int, contentTop: CGFloat, width: CGFloat) -> CGRect {
    let total = CGFloat(columns) * columnWidth + CGFloat(columns - 1) * Self.columnSpacing
    let left = (width - total) / 2
    let row = self.row(of: index)
    let column = max(index, 0) % max(columns, 1)
    let rowHeight = cellHeight + Self.rowSpacing
    let cellTop = contentTop + Self.topPadding + CGFloat(row) * rowHeight
    return CGRect(
      x: left + CGFloat(column) * (columnWidth + Self.columnSpacing),
      y: cellTop + Self.headerRow + Self.belowHeader,
      width: columnWidth,
      height: faceHeight
    )
  }

  public func isBackground(_ point: CGPoint, count: Int, contentTop: CGFloat, geometry: DeckGeometry) -> Bool {
    guard point.y + contentTop < geometry.bandExclusionY else { return false }
    let header = Self.headerRow + Self.belowHeader
    return !(0..<count).contains { index in
      let face = faceFrame(at: index, contentTop: 0, width: geometry.width)
      return CGRect(x: face.minX, y: face.minY - header, width: face.width, height: cellHeight).contains(point)
    }
  }

  public func restingContentTop(for index: Int, count: Int, height: CGFloat) -> CGFloat {
    let totalRows = rows(count: count)
    guard totalRows > 0 else { return top }
    let contentHeight = Self.topPadding + CGFloat(totalRows) * cellHeight + CGFloat(max(totalRows - 1, 0)) * Self.rowSpacing
    let minTop = min(top, height - bottom - contentHeight)
    let rowHeight = cellHeight + Self.rowSpacing
    let cellCenter = Self.topPadding + CGFloat(row(of: index)) * rowHeight + cellHeight / 2
    let viewportCenter = top + (height - top - bottom) / 2
    return min(max(viewportCenter - cellCenter, minTop), top)
  }

  public func visibleSlots(count: Int, contentTop: CGFloat, height: CGFloat, width: CGFloat) -> [Slot] {
    guard count > 0, columns > 0 else { return [] }
    let rowHeight = cellHeight + Self.rowSpacing
    let origin = contentTop + Self.topPadding
    let firstRow = max(Int(((-origin) / rowHeight).rounded(.down)), 0)
    let lastRow = min(Int(((height - origin) / rowHeight).rounded(.down)), (count - 1) / columns)
    guard firstRow <= lastRow else { return [] }
    let total = CGFloat(columns) * columnWidth + CGFloat(columns - 1) * Self.columnSpacing
    let left = (width - total) / 2
    return (firstRow...lastRow).flatMap { row in
      (0..<columns).compactMap { column -> Slot? in
        let index = row * columns + column
        guard index < count else { return nil }
        return Slot(
          index: index,
          center: CGPoint(
            x: left + CGFloat(column) * (columnWidth + Self.columnSpacing) + columnWidth / 2,
            y: origin + CGFloat(row) * rowHeight + cellHeight / 2
          )
        )
      }
    }
  }

  public static func swipeCloses(dx: CGFloat, velocity: CGFloat, width: CGFloat) -> Bool {
    let along = dx >= 0 ? velocity : -velocity
    if along >= swipeCloseVelocity { return true }
    if along <= swipeKeepVelocity { return false }
    return abs(dx) + along * DeckGeometry.Paging.releaseProjection > width * 0.4
  }

  public static func swipeOpacity(dx: CGFloat, width: CGFloat) -> CGFloat {
    let share = min(abs(dx) / max(width, 1), 1)
    return 1 - (1 - swipeFadeFloor) * share
  }

  public static func swipeFlyDistance(dx: CGFloat, width: CGFloat) -> CGFloat {
    (dx >= 0 ? 1 : -1) * (2 * width + abs(dx))
  }

  public static func swipeDepartureOffset(dx: CGFloat, width: CGFloat) -> CGFloat {
    swipeFlyDistance(dx: dx, width: width) - dx
  }
}
