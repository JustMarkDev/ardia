#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct DeckWarmup: ViewModifier {
  static let reach = 2
  static let idle: Duration = .milliseconds(600)

  let controller: DeckController
  let selectedId: String?

  @Environment(\.displayScale) private var displayScale
  @State private var width: CGFloat = 0

  public init(controller: DeckController, selectedId: String?) {
    self.controller = controller
    self.selectedId = selectedId
  }

  public func body(content: Content) -> some View {
    content
      .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
      .task(id: Key(selectedId: selectedId, width: width)) {
        guard width > 0 else { return }
        try? await Task.sleep(for: Self.idle)
        guard !Task.isCancelled else { return }
        let snapshot = controller.source.snapshot
        let shown = controller.deck.layout == .stack ? snapshot.arranged(by: snapshot.stack) : snapshot
        let ids = Self.neighbors(of: selectedId, in: shown.tabs)
        let thumbnails = controller.thumbnails
        let pixels = Int(width * DeckGeometry.Arc.cardWidthRatio * displayScale)
        for id in ids {
          guard !Task.isCancelled else { return }
          _ = await thumbnails.load(id, maxPixel: pixels)
        }
      }
  }

  static func neighbors(of id: String?, in tabs: [DeckTab]) -> [String] {
    guard let id, let index = tabs.firstIndex(where: { $0.id == id }) else { return [] }
    let range = max(index - reach, 0)...min(index + reach, tabs.count - 1)
    return tabs[range].filter { !$0.isPrivate && $0.id != id }.map(\.id)
  }

  private struct Key: Equatable {
    let selectedId: String?
    let width: CGFloat
  }
}
#endif
