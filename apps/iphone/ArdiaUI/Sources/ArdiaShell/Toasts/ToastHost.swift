import ArdiaDesign
import SwiftUI

public struct ToastHost: View {
  let center: ToastCenter
  let anchor: ToastAnchor
  let miniPlayerShowing: Bool
  let keyboardHeight: CGFloat
  let screen: CGSize
  let safeArea: EdgeInsets

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.scenePhase) private var scenePhase
  @State private var keyboardWasUpOnArrival = false

  public init(center: ToastCenter, anchor: ToastAnchor, miniPlayerShowing: Bool, keyboardHeight: CGFloat, screen: CGSize, safeArea: EdgeInsets) {
    self.center = center
    self.anchor = anchor
    self.miniPlayerShowing = miniPlayerShowing
    self.keyboardHeight = keyboardHeight
    self.screen = screen
    self.safeArea = safeArea
  }

  public var body: some View {
    let placement = ToastPlacement.resolve(
      screen: screen,
      safeArea: safeArea,
      anchor: anchor,
      miniPlayerShowing: miniPlayerShowing,
      keyboardHeight: keyboardHeight,
      keyboardWasUpOnArrival: keyboardWasUpOnArrival
    )
    ZStack(alignment: placement.isTop ? .top : .bottom) {
      Color.clear
      if let toast = center.current {
        ToastCard(toast: toast, corner: placement.corner, center: center)
          .padding(.horizontal, placement.side)
          .padding(placement.isTop ? .top : .bottom, placement.offset)
          .transition(transition)
          .id(toast.key)
      }
    }
    .transaction(value: center.current?.key) { transaction in
      if transaction.animation == nil { transaction.animation = Motion.layout.animation(reduceMotion: reduceMotion) }
    }
    .onChange(of: center.generation) { _, _ in
      keyboardWasUpOnArrival = keyboardHeight > 0
      if let toast = center.current {
        AccessibilityNotification.Announcement(toast.announcement).post()
      }
    }
    .onChange(of: scenePhase) { _, phase in
      if phase == .active { center.release() } else { center.hold() }
    }
  }

  private var transition: AnyTransition {
    if reduceMotion { return .opacity }
    return .asymmetric(
      insertion: .offset(y: ToastTokens.enterOffset).combined(with: .scale(scale: ToastTokens.enterScale, anchor: .bottom)).combined(with: .opacity),
      removal: .offset(y: ToastTokens.exitDrop).combined(with: .opacity)
    )
  }
}

extension ToastPlacement {
  var isTop: Bool {
    if case .top = edge { return true }
    return false
  }

  var offset: CGFloat {
    switch edge {
    case .top(let value), .bottom(let value): value
    }
  }
}

struct ToastCard: View {
  let toast: Toast
  let corner: CGFloat
  let center: ToastCenter

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @State private var drag: CGFloat = 0
  @ScaledMetric(relativeTo: .subheadline) private var firstLineCenter = ToastTokens.firstLineCenter
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    let inner = ToastTokens.innerCorner(corner)
    let layout = dynamicTypeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(alignment: .leading, spacing: ToastTokens.spacing))
      : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: ToastTokens.spacing))
    layout {
      Image(systemName: toast.systemImage)
        .font(.system(size: ToastTokens.iconSize, weight: .semibold))
        .foregroundStyle(toast.tone == .warning ? AnyShapeStyle(ColorRoles.warningGlyph.color) : AnyShapeStyle(SemanticColor.text.scheme.style))
        .frame(width: ToastTokens.tileSide, height: ToastTokens.tileSide)
        .background(tileFill, in: .rect(cornerRadius: inner, style: .continuous))
        .symbolSwap()
        .alignmentGuide(.firstTextBaseline) { [firstLineCenter] in $0[VerticalAlignment.center] + firstLineCenter }
      VStack(alignment: .leading, spacing: ToastTokens.textSpacing) {
        Text(toast.title)
          .textRole(.supporting)
          .fontWeight(.semibold)
          .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 3)
        if let detail = toast.detail {
          Text(detail)
            .textRole(.caption)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
        }
      }
      .contentTransition(.opacity)
      .animation(Motion.crossfade.animation, value: toast.title)
      .frame(maxWidth: .infinity, alignment: .leading)
      if let action = toast.action {
        Button(action.title) { center.runAction() }
          .textRole(.caption)
          .fontWeight(.semibold)
          .foregroundStyle(ToastTokens.plate.color)
          .padding(.vertical, ToastTokens.actionVerticalPadding)
          .padding(.horizontal, ToastTokens.actionHorizontalPadding)
          .frame(minHeight: ToastTokens.actionMinHeight)
          .background(SemanticColor.text.color, in: .rect(cornerRadius: inner, style: .continuous))
          .frame(minHeight: HitTarget.minimum)
          .contentShape(.rect)
          .buttonStyle(.ardiaFilled)
      }
    }
    .padding(.horizontal, ToastTokens.padding)
    .padding(.vertical, max(ToastTokens.padding - (toast.action == nil ? 0 : (HitTarget.minimum - ToastTokens.actionMinHeight) / 2), 0))
    .frame(minHeight: ToastTokens.minHeight)
    .background { surface }
    .offset(y: drag)
    .contentShape(.rect(cornerRadius: corner, style: .continuous))
    .gesture(dragToDismiss)
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.isStaticText)
    .accessibilityActions {
      if let action = toast.action {
        Button(action.title) { center.runAction() }
      }
      Button("Dismiss") { center.dismiss() }
    }
  }

  private var tileFill: Color {
    toast.tone == .warning ? ColorRoles.warningTile.color : ToastTokens.neutralTile.color
  }

  @ViewBuilder
  private var surface: some View {
    let shape = RoundedRectangle(cornerRadius: corner, style: .continuous)
    if reduceTransparency {
      shape
        .fill(ToastTokens.plate.color)
        .overlay { shape.strokeBorder(ToastTokens.border.color, lineWidth: 1 / 3) }
        .shadow(color: ToastTokens.shadow.color, radius: ToastTokens.shadowRadius, y: ToastTokens.shadowY)
    } else {
      Color.clear.clarityGlass(.regular, in: shape)
    }
  }

  private var dragToDismiss: some Gesture {
    DragGesture(minimumDistance: 4)
      .onChanged { value in
        center.hold()
        let y = value.translation.height
        drag = y < 0 ? y * ToastTokens.upwardResistance : y
      }
      .onEnded { value in
        let y = value.translation.height
        let projected = value.velocity.height * ToastTokens.projectionFactor
        if ToastCard.dismisses(translation: y, projected: projected) {
          let remaining = max(ToastTokens.minHeight + ToastTokens.exitDrop - y, 1)
          withAnimation(reduceMotion ? Motion.fade : Motion.handoff.animation(velocity: value.velocity.height, over: remaining)) {
            center.dismiss()
          }
        } else {
          withAnimation(Motion.handoff.animation) { drag = 0 }
          center.release()
        }
      }
  }

  static func dismisses(translation: CGFloat, projected: CGFloat) -> Bool {
    translation > ToastTokens.dismissDistance || projected > ToastTokens.dismissProjection
  }
}
