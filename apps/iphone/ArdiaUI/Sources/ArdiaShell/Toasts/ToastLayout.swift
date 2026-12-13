import ArdiaDesign
import SwiftUI

nonisolated public enum ToastAnchor: Hashable, Sendable {
  case barTop(fromBottom: CGFloat)
  case none
}

nonisolated public struct ToastPlacement: Hashable, Sendable {
  public enum Edge: Hashable, Sendable {
    case top(CGFloat)
    case bottom(CGFloat)
  }

  public let edge: Edge
  public let side: CGFloat
  public let corner: CGFloat

  public static func resolve(
    screen: CGSize,
    safeArea: EdgeInsets,
    anchor: ToastAnchor,
    miniPlayerShowing: Bool,
    keyboardHeight: CGFloat,
    keyboardWasUpOnArrival: Bool,
    model: String? = nil
  ) -> ToastPlacement {
    let insets = BarInsets(screen: screen, model: model)
    let safeSide = max(safeArea.leading, safeArea.trailing)
    let side = insets.sideInset(safeSide: safeSide)
    let corner = ToastTokens.corner(displayCorner: insets.displayCorner?.radius ?? 0, sideInset: insets.edge)
    if keyboardWasUpOnArrival, keyboardHeight > 0 {
      return ToastPlacement(edge: .top(safeArea.top + ToastTokens.keyboardTopGap), side: side, corner: corner)
    }
    var bottom: CGFloat =
      switch anchor {
      case .barTop(let fromBottom): fromBottom + ToastTokens.barGap
      case .none: safeArea.bottom + ToastTokens.barGap
      }
    if miniPlayerShowing { bottom += ToastTokens.miniPlayerLift }
    if keyboardHeight > 0 { bottom = max(bottom, keyboardHeight + ToastTokens.barGap) }
    return ToastPlacement(edge: .bottom(bottom), side: side, corner: corner)
  }
}
