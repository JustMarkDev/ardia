import ArdiaDesign
import SwiftUI

struct DrawnAppIcon: View {
  var body: some View {
    Canvas { context, size in
      let unit = min(size.width, size.height)
      let sun = CGRect(x: unit * 0.38, y: unit * 0.16, width: unit * 0.26, height: unit * 0.26)
      context.fill(Path(ellipseIn: sun), with: .linearGradient(
        Gradient(colors: [RGBA(hex: 0xFFCB45).color, RGBA(hex: 0xF5A812).color]),
        startPoint: CGPoint(x: sun.minX, y: sun.minY),
        endPoint: CGPoint(x: sun.maxX, y: sun.maxY)
      ))
      var back = Path()
      back.move(to: CGPoint(x: unit * 0.17, y: unit * 0.80))
      back.addCurve(to: CGPoint(x: unit * 0.62, y: unit * 0.52), control1: CGPoint(x: unit * 0.15, y: unit * 0.42), control2: CGPoint(x: unit * 0.45, y: unit * 0.50))
      back.addLine(to: CGPoint(x: unit * 0.62, y: unit * 0.80))
      back.closeSubpath()
      context.fill(back, with: .color(RGBA(hex: 0x8DAF63).color))
      var front = Path()
      front.move(to: CGPoint(x: unit * 0.18, y: unit * 0.84))
      front.addCurve(to: CGPoint(x: unit * 0.70, y: unit * 0.42), control1: CGPoint(x: unit * 0.40, y: unit * 0.70), control2: CGPoint(x: unit * 0.55, y: unit * 0.42))
      front.addCurve(to: CGPoint(x: unit * 0.84, y: unit * 0.82), control1: CGPoint(x: unit * 0.86, y: unit * 0.42), control2: CGPoint(x: unit * 0.86, y: unit * 0.70))
      front.closeSubpath()
      context.fill(front, with: .color(RGBA(hex: 0x17604B).color))
    }
  }
}
