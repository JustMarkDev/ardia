import SwiftUI

public struct IncognitoEyes: View {
  public enum Size {
    public static let bar: CGFloat = 28
    public static let pill: CGFloat = 22.75
    public static let searchToggle: CGFloat = 15.6
  }

  let isOpen: Bool
  let size: CGFloat

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var squash: CGFloat = 1
  @State private var lidsShown = false

  public init(isOpen: Bool = true, size: CGFloat) {
    self.isOpen = isOpen
    self.size = size
  }

  public var body: some View {
    ZStack {
      Image(systemName: "eyes")
        .font(.system(size: size))
        .scaleEffect(x: 1, y: squash, anchor: .center)
        .opacity(lidsShown ? 0 : 1)
      ClosedLids()
        .stroke(style: StrokeStyle(lineWidth: max(0.09 * size, 1), lineCap: .round))
        .frame(width: size * 1.2, height: size * 0.6)
        .opacity(lidsShown ? 1 : 0)
    }
    .accessibilityHidden(true)
    .onAppear { settle(open: isOpen) }
    .onChange(of: isOpen) { _, open in animate(open: open) }
  }

  private func settle(open: Bool) {
    squash = open ? 1 : 0.08
    lidsShown = !open
  }

  private func animate(open: Bool) {
    if reduceMotion {
      withAnimation(Motion.fade) { settle(open: open) }
      return
    }
    withAnimation(Motion.snap.animation) { squash = open ? 1 : 0.08 }
    withAnimation(Motion.fade.delay(open ? 0 : Motion.fadeDuration / 2)) { lidsShown = !open }
  }
}

nonisolated struct ClosedLids: Shape {
  func path(in rect: CGRect) -> Path {
    var path = Path()
    let y = rect.minY + rect.height * 0.3
    for share in [0.27, 0.73] {
      let center = rect.minX + rect.width * share
      path.move(to: CGPoint(x: center - rect.width * 0.16, y: y))
      path.addQuadCurve(
        to: CGPoint(x: center + rect.width * 0.16, y: y),
        control: CGPoint(x: center, y: y + rect.height * 0.4)
      )
    }
    return path
  }
}

#Preview("Incognito Eyes") {
  @Previewable @State var open = true
  VStack(spacing: Spacing.large) {
    IncognitoEyes(isOpen: open, size: IncognitoEyes.Size.bar)
    IncognitoEyes(isOpen: open, size: IncognitoEyes.Size.searchToggle)
    Button(open ? "Close" : "Open") { open.toggle() }
  }
  .padding()
}
