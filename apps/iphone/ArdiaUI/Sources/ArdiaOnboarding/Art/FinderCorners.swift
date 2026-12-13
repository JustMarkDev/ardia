import SwiftUI

struct FinderCorners: Shape {
  let arm: CGFloat

  nonisolated func path(in rect: CGRect) -> Path {
    var path = Path()
    let corners: [(CGPoint, CGFloat, CGFloat)] = [
      (CGPoint(x: rect.minX, y: rect.minY), 1, 1),
      (CGPoint(x: rect.maxX, y: rect.minY), -1, 1),
      (CGPoint(x: rect.minX, y: rect.maxY), 1, -1),
      (CGPoint(x: rect.maxX, y: rect.maxY), -1, -1),
    ]
    for (corner, dx, dy) in corners {
      path.move(to: CGPoint(x: corner.x, y: corner.y + dy * arm))
      path.addLine(to: corner)
      path.addLine(to: CGPoint(x: corner.x + dx * arm, y: corner.y))
    }
    return path
  }
}
