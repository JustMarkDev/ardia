#if os(iOS)
import ArdiaDesign
import SwiftUI

struct PageMenuTiles: View {
  let isEnabled: Bool
  let isPrivate: Bool
  @State private var order = PageMenuTile.preferredOrder()

  let run: (PageMenuTile) -> Void
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @State private var width: CGFloat = 0

  var body: some View {
    let scale = Typography.fontScale(for: dynamicTypeSize)
    let columns = width > 0 ? PageMenuLayout.tileColumns(available: width, captions: PageMenuTile.allCases.map(\.title), fontScale: scale) : 4
    let grid = Array(repeating: GridItem(.flexible(), spacing: PageMenuLayout.spacing, alignment: .top), count: columns)
    LazyVGrid(columns: grid, spacing: PageMenuLayout.spacing) {
      ForEach(order) { tile in
        TileButton(tile: tile, square: columns == 4, unlimited: scale >= LargeTextThreshold.pageMenuTitleBelowButtons, isEnabled: isEnabled) {
          if !isPrivate { tile.recordUse() }
          run(tile)
        }
      }
    }
    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
  }
}

private struct TileButton: View {
  let tile: PageMenuTile
  let square: Bool
  let unlimited: Bool
  let isEnabled: Bool
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      VStack(spacing: 6) {
        Color(.secondarySystemGroupedBackground)
          .aspectRatio(square ? 1 : nil, contentMode: .fit)
          .frame(maxWidth: .infinity, minHeight: 64)
          .overlay {
            Image(systemName: tile.systemImage)
              .font(.system(size: 26))
              .foregroundStyle(isEnabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
          }
          .clipShape(.rect(cornerRadius: PageMenuLayout.tileCorner, style: .continuous))
        Text(tile.title)
          .font(.caption.weight(.medium))
          .foregroundStyle(isEnabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
          .multilineTextAlignment(.center)
          .lineLimit(unlimited ? nil : 2)
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityHidden(true)
      }
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaFilled)
    .disabled(!isEnabled)
    .accessibilityLabel(Text(tile.title))
  }
}
#endif
