import ArdiaDesign
import CoreGraphics
import Foundation

nonisolated public struct DeckGeometry: Hashable, Sendable {
  public enum Arc {
    public static let cardWidthRatio: CGFloat = 0.655
    public static let step: CGFloat = 0.844
    public static let peek: CGFloat = 0.264
    public static let tail: CGFloat = 0.091
    public static let focusNudge: CGFloat = 0.03
    public static let centerRatio: CGFloat = 0.514
    public static let cardCorner: CGFloat = 20
    public static let nearShrink: CGFloat = 0.02
    public static let farShrink: CGFloat = 0.07
    public static let leastScale: CGFloat = 0.6
    public static let dimStep: CGFloat = 0.07
    public static let dimReach: CGFloat = 2
  }

  public enum Band {
    public static let chromeHeight: CGFloat = 48
    public static let chromeGap: CGFloat = 21
    public static let headerHeight: CGFloat = 20
    public static let belowBar: CGFloat = 32
    public static let minimum: CGFloat = 120
  }

  public enum Paging {
    public static let projection: CGFloat = 0.4
    public static let maxCards: CGFloat = 6
    public static let releaseProjection: CGFloat = 0.1
    public static let mountReach = 9
    public static let restSpeed: Double = 1
    public static let rubber: CGFloat = 0.55
  }

  public static let liftResistance: CGFloat = 0.12
  public static let throwLaunch: CGFloat = -900
  public static let throwAcceleration: CGFloat = 16_000
  public static let closeFlick: CGFloat = -380
  public static let keepSpeed: CGFloat = 100
  public static let liftFade: CGFloat = 120
  public static let headerGap: CGFloat = 8

  public let width: CGFloat
  public let height: CGFloat
  public let safeTop: CGFloat
  public let safeSide: CGFloat
  let keyboardBottom: CGFloat
  public let cardWidth: CGFloat
  public let cardHeight: CGFloat
  public let spacing: CGFloat
  public let focusLeading: CGFloat
  public let tail: CGFloat
  public let leftReach: CGFloat
  public let cardCenterY: CGFloat
  public let barCenterY: CGFloat
  public let screenCorner: CGFloat
  public let insets: BarInsets

  public init(screen: CGSize, safeTop: CGFloat, safeSide: CGFloat = 0, safeBottom: CGFloat = 0, keyboardBottom: CGFloat = 0, insets: BarInsets? = nil) {
    let w = max(screen.width.isFinite ? screen.width : 1, 1)
    let h = max(screen.height.isFinite ? screen.height : 1, 1)
    let insets = insets ?? BarInsets(screen: CGSize(width: w, height: h), safeBottom: safeBottom)
    let barCenter = insets.barCenterFromBottom
    let bandTop = safeTop + Band.chromeHeight + Band.chromeGap + Band.headerHeight
    let bandBottom = h - barCenter - Band.belowBar
    let band = max(bandBottom - bandTop, Band.minimum)
    let aspect = h / w
    let cardWidth = min(w * Arc.cardWidthRatio, band / aspect)
    let cardHeight = cardWidth * aspect
    let spacing = cardWidth * Arc.step
    let peek = cardWidth * Arc.peek
    let tail = cardWidth * Arc.tail
    self.width = w
    self.height = h
    self.safeTop = safeTop
    self.safeSide = safeSide
    self.keyboardBottom = keyboardBottom
    self.insets = insets
    self.cardWidth = cardWidth
    self.cardHeight = cardHeight
    self.spacing = spacing
    self.tail = tail
    focusLeading = max((w - spacing) / 2 - cardWidth * Arc.focusNudge, safeSide + peek)
    leftReach = Self.reach(peek: peek - tail, spacing: spacing - tail)
    cardCenterY = min(max(h * Arc.centerRatio, bandTop + cardHeight / 2), bandBottom - cardHeight / 2)
    barCenterY = h - barCenter
    screenCorner = insets.displayCorner?.radius ?? 0
  }

  static func reach(peek: CGFloat, spacing: CGFloat) -> CGFloat {
    let clamped = max(peek, 8)
    var value = clamped
    for _ in 0..<6 { value = clamped / (1 - exp(-spacing / value)) }
    return value
  }

  public var cardCorner: CGFloat { Arc.cardCorner }

  public var cardScale: CGFloat { cardWidth / width }

  public func pileScale(_ relative: CGFloat) -> CGFloat {
    guard relative < 0 else { return 1 }
    let back = -relative
    return max(1 - Arc.nearShrink * min(back, 1) - Arc.farShrink * max(back - 1, 0), Arc.leastScale)
  }

  public func dim(_ relative: CGFloat) -> CGFloat {
    guard relative < 0 else { return 0 }
    return min(-relative, Arc.dimReach) * Arc.dimStep
  }

  public func leading(_ relative: CGFloat) -> CGFloat {
    if relative < 0 {
      return focusLeading - leftReach * (1 - exp(relative * (spacing - tail) / leftReach)) + tail * relative
    }
    return focusLeading + spacing * relative
  }

  public func cardFrame(_ relative: CGFloat, lift: CGFloat = 0) -> CGRect {
    let scale = pileScale(relative)
    let w = cardWidth * scale
    let h = cardHeight * scale
    let centerX = leading(relative) + cardWidth / 2
    return CGRect(x: centerX - w / 2, y: cardCenterY + lift - h / 2, width: w, height: h)
  }

  public func visibleWidth(_ relative: CGFloat, isLast: Bool) -> CGFloat {
    let left = leading(relative)
    let covered = isLast ? cardWidth : min(cardWidth, max(0, leading(relative + 1) - left))
    return min(covered, max(0, width - left))
  }

  public static func rubberBand(_ scroll: CGFloat, count: Int) -> CGFloat {
    let upper = CGFloat(max(count - 1, 0))
    if scroll < 0 { return -resist(-scroll) }
    if scroll > upper { return upper + resist(scroll - upper) }
    return scroll
  }

  private static func resist(_ overshoot: CGFloat) -> CGFloat {
    1 - 1 / (overshoot * Paging.rubber + 1)
  }

  private static func overshoot(_ scroll: CGFloat, count: Int) -> CGFloat {
    let upper = CGFloat(max(count - 1, 0))
    if scroll < 0 { return min(-scroll, 0.999) }
    if scroll > upper { return min(scroll - upper, 0.999) }
    return 0
  }

  public static func unrubberBand(_ shown: CGFloat, count: Int) -> CGFloat {
    let resisted = overshoot(shown, count: count)
    guard resisted > 0 else { return shown }
    let free = (1 / (1 - resisted) - 1) / Paging.rubber
    return shown < 0 ? -free : CGFloat(max(count - 1, 0)) + free
  }

  public static func rubberSlope(_ shown: CGFloat, count: Int) -> CGFloat {
    let resisted = overshoot(shown, count: count)
    guard resisted > 0 else { return 1 }
    return Paging.rubber * (1 - resisted) * (1 - resisted)
  }

  public func scrollDuringDrag(start: CGFloat, dx: CGFloat, count: Int) -> CGFloat {
    Self.rubberBand(start - dx / spacing, count: count)
  }

  public func settleTarget(scroll: CGFloat, velocity: CGFloat, count: Int) -> Int {
    guard count > 0 else { return 0 }
    let travel = min(max(velocity / spacing * Paging.projection, -Paging.maxCards), Paging.maxCards)
    return min(max(Int((scroll - travel).rounded(.toNearestOrAwayFromZero)), 0), count - 1)
  }

  public static func shouldClose(translation: CGFloat, velocity: CGFloat, cardHeight: CGFloat) -> Bool {
    guard translation < 0 else { return false }
    if velocity < closeFlick { return true }
    if velocity > keepSpeed { return false }
    return -(translation + velocity * Paging.releaseProjection) > cardHeight / 5
  }

  public static func lift(_ dy: CGFloat) -> CGFloat {
    dy < 0 ? dy : dy * liftResistance
  }

  public static func unlift(_ offset: CGFloat) -> CGFloat {
    offset < 0 ? offset : offset / liftResistance
  }

  public var flyAway: CGFloat { -(cardCenterY + cardHeight) }

  public var throwTarget: CGFloat { flyAway * 4 }

  public func throwToken(from lift: CGFloat, velocity: CGFloat) -> SpringToken {
    let distance = max(lift - throwTarget, 1)
    let speed = max(-velocity, 0)
    let omega = (speed + (speed * speed + distance * Self.throwAcceleration).squareRoot()) / distance
    return SpringToken(response: Double(2 * .pi / omega), damping: 1)
  }

  public static func focusedIndex(scroll: CGFloat, count: Int) -> Int {
    min(max(Int(scroll.rounded(.toNearestOrAwayFromZero)), 0), max(count - 1, 0))
  }

  public static func initialScroll(count: Int) -> CGFloat {
    CGFloat(max(0, count - 2))
  }

  public static func returnScroll(index: Int, leftAt: CGFloat?) -> CGFloat {
    guard let leftAt, Int(leftAt.rounded(.toNearestOrAwayFromZero)) == index else { return CGFloat(index) }
    return leftAt
  }

  public static func scrollAfterChange(was: [String], next: [String], scroll: CGFloat) -> CGFloat {
    guard !next.isEmpty else { return 0 }
    let focused = was.isEmpty ? nil : was[focusedIndex(scroll: scroll, count: was.count)]
    if let focused, let stays = next.firstIndex(of: focused) {
      return clampTail(CGFloat(stays), was: was, next: next)
    }
    let removedAt = focused.flatMap { was.firstIndex(of: $0) } ?? 0
    let rounded = Int(scroll.rounded())
    let shifted = removedAt < rounded ? rounded - 1 : rounded
    return clampTail(CGFloat(min(max(shifted, 0), next.count - 1)), was: was, next: next)
  }

  private static func clampTail(_ position: CGFloat, was: [String], next: [String]) -> CGFloat {
    let onlyTail = next.count < was.count && next.indices.allSatisfy { next[$0] == was[$0] }
    return onlyTail ? min(position, initialScroll(count: next.count)) : position
  }

  public func cardIndex(at point: CGPoint, count: Int, scroll: CGFloat, mountedAround: Int? = nil, offset: (Int) -> CGFloat = { _ in 0 }) -> Int? {
    let center = mountedAround.map { CGFloat($0) } ?? scroll
    return mountedRange(scroll: center, count: count).last { index in
      cardFrame(CGFloat(index) - scroll + offset(index)).contains(point)
    }
  }

  public func isBackground(
    _ point: CGPoint, count: Int, scroll: CGFloat, offset: (Int) -> CGFloat = { _ in 0 }, lift: (Int) -> CGFloat = { _ in 0 }
  ) -> Bool {
    guard point.y < bandExclusionY else { return false }
    let header = Self.headerGap + Band.headerHeight
    return !mountedRange(scroll: scroll, count: count).contains { index in
      let card = cardFrame(CGFloat(index) - scroll + offset(index), lift: lift(index))
      return CGRect(x: card.minX, y: card.minY - header, width: card.width, height: card.height + header).contains(point)
    }
  }

  public func coverIndices(over index: Int, count: Int, scroll: CGFloat, offset: (Int) -> CGFloat = { _ in 0 }) -> [Int] {
    let covered = cardFrame(CGFloat(index) - scroll + offset(index))
    return mountedRange(scroll: scroll, count: count).filter { later in
      later > index && cardFrame(CGFloat(later) - scroll + offset(later)).intersects(covered)
    }
  }

  public func mountedRange(scroll: CGFloat, count: Int) -> Range<Int> {
    guard count > 0 else { return 0..<0 }
    let anchor = Self.focusedIndex(scroll: scroll, count: count)
    let lower = max(anchor - Paging.mountReach, 0)
    let upper = min(anchor + Paging.mountReach, count - 1)
    return lower..<(upper + 1)
  }

  public var bandExclusionY: CGFloat { barCenterY - 28 }
}
