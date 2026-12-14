import SwiftUI

public struct ScreenLayoutReader: ViewModifier {
  let forced: DuoCanvas.Mode?
  @State private var space = ScreenSpace()

  public init(forced: DuoCanvas.Mode?) {
    self.forced = forced
  }

  public func body(content: Content) -> some View {
    DuoCanvasFrame(canvas: DuoCanvas.canvas(for: forced, fitting: space.screen)) {
      content
        .environment(\.screenLayout, DuoCanvas.layout(space, forced: forced))
        .environment(\.screenSpace, space)
    }
    .background {
      ScreenProbe(space: $space)
        .ignoresSafeArea(.keyboard)
    }
  }
}

extension View {
  public func readsScreenLayout(forced: DuoCanvas.Mode? = nil) -> some View {
    modifier(ScreenLayoutReader(forced: forced))
  }
}

private struct DuoCanvasFrame<Content: View>: View {
  let canvas: CGSize?
  @ViewBuilder let content: () -> Content

  var body: some View {
    if let canvas {
      ZStack {
        DuoInk.canvasBack.ignoresSafeArea()
        content()
          .frame(width: canvas.width, height: canvas.height)
          .clipShape(.rect(cornerRadius: DuoMetrics.canvasRadius, style: .continuous))
      }
    } else {
      content()
    }
  }
}

private struct ScreenProbe: View {
  @Binding var space: ScreenSpace
  @State private var hinge = ScreenSpace.Hinge.none
  @State private var divisions: [CGRect] = []
  @State private var frame = ProbeFrame()

  var body: some View {
    Color.clear
      .onGeometryChange(for: ProbeFrame.self) { proxy in
        ProbeFrame(size: proxy.size, insets: proxy.safeAreaInsets)
      } action: { frame = $0 }
      .modifier(DivisionProbe(divisions: $divisions))
      .modifier(HingeProbe(hinge: $hinge))
      .allowsHitTesting(false)
      .accessibilityHidden(true)
      .onChange(of: ProbeReading(frame: frame, hinge: hinge, divisions: divisions), initial: true) { _, reading in
        let next = ScreenSpace(size: reading.frame.size, safeInsets: reading.frame.insets, divisions: reading.divisions, hinge: reading.hinge)
        if next != space { space = next }
      }
  }
}

nonisolated private struct ProbeFrame: Equatable {
  var size: CGSize = .zero
  var insets = EdgeInsets()

  static func == (lhs: ProbeFrame, rhs: ProbeFrame) -> Bool {
    ScreenSpace(size: lhs.size, safeInsets: lhs.insets) == ScreenSpace(size: rhs.size, safeInsets: rhs.insets)
  }
}

nonisolated private struct ProbeReading: Equatable {
  var frame: ProbeFrame
  var hinge: ScreenSpace.Hinge
  var divisions: [CGRect]
}

public struct DivisionProbe: ViewModifier {
  @Binding var divisions: [CGRect]

  public init(divisions: Binding<[CGRect]>) {
    _divisions = divisions
  }

  public func body(content: Content) -> some View {
    #if os(iOS)
    if #available(iOS 27.1, *) {
      content.onGeometryChange(for: [CGRect].self) { proxy in
        proxy.reservedRegions(kind: .division, layoutDirectionBehavior: .fixed).filter(\.isActive).map(\.frame)
      } action: { divisions = $0 }
    } else {
      content
    }
    #else
    content
    #endif
  }
}

public struct HingeProbe: ViewModifier {
  @Binding var hinge: ScreenSpace.Hinge

  public init(hinge: Binding<ScreenSpace.Hinge>) {
    _hinge = hinge
  }

  public func body(content: Content) -> some View {
    #if os(iOS)
    if #available(iOS 27.1, *) {
      content.onHingeChange { _, context in
        hinge = Self.hinge(context.hinge)
      }
    } else {
      content
    }
    #else
    content
    #endif
  }

  #if os(iOS)
  @available(iOS 27.1, *)
  private static func hinge(_ hinge: DeviceHinge?) -> ScreenSpace.Hinge {
    guard let status = hinge?.status else { return .none }
    switch status {
    case .closed: return .closed
    case .partiallyOpen: return .partiallyOpen
    case .fullyOpen: return .fullyOpen
    default: return .none
    }
  }
  #endif
}
