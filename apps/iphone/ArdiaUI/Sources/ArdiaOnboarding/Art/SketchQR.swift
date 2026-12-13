import ArdiaDesign
import SwiftUI

struct SketchQR: View {
  let side: CGFloat
  let color: Color

  private static let cells = SketchQRCode.cells

  var body: some View {
    Canvas { context, size in
      let cell = size.width / CGFloat(SketchQRCode.side)
      var path = Path()
      for (x, y) in Self.cells {
        path.addRect(CGRect(x: CGFloat(x) * cell, y: CGFloat(y) * cell, width: cell, height: cell))
      }
      context.fill(path, with: .color(color))
    }
    .frame(width: side, height: side)
  }
}
