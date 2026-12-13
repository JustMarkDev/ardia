import SwiftUI

public struct ArdiaLogoMark: View {
  public var outline: Bool
  public var outlineWeight: CGFloat

  public init(outline: Bool = true, outlineWeight: CGFloat = 0.075) {
    self.outline = outline
    self.outlineWeight = outlineWeight
  }

  public var body: some View {
    Canvas { context, size in
      let width = outline ? size.width * outlineWeight : 0
      let shapes = LogoGeometry.shapes(in: CGRect(origin: .zero, size: size).insetBy(dx: width / 2 + 1, dy: width / 2 + 1))
      if outline {
        let style = StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round)
        for shape in shapes {
          context.stroke(shape.path, with: .color(.white), style: style)
          context.fill(shape.path, with: .color(.white))
        }
      }
      for shape in shapes {
        context.fill(shape.path, with: .linearGradient(
          Gradient(colors: [shape.top, shape.bottom]),
          startPoint: CGPoint(x: shape.path.boundingRect.midX, y: shape.path.boundingRect.minY),
          endPoint: CGPoint(x: shape.path.boundingRect.midX, y: shape.path.boundingRect.maxY)
        ))
      }
    }
    .aspectRatio(LogoGeometry.aspectRatio, contentMode: .fit)
    .accessibilityHidden(true)
  }
}
