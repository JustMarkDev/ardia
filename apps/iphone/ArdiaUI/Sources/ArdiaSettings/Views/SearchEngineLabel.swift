#if os(iOS)
import ArdiaDesign
import SwiftUI
import UIKit

struct SearchEngineLabel: View {
  let engine: SearchEngineRow
  var metrics = SettingsTileMetrics()

  var body: some View {
    if let logo = UIImage(named: "SearchEngine-\(engine.id)") {
      let side = metrics.side
      let inset = metrics.titleInset
      let shape = RoundedRectangle(cornerRadius: Radius.badge * side / SettingsIconTile.side, style: .continuous)
      let layout = metrics.stacked
        ? AnyLayout(VStackLayout(alignment: .leading, spacing: Spacing.tight))
        : AnyLayout(HStackLayout(spacing: Spacing.small))
      layout {
        Image(uiImage: logo)
          .renderingMode(.original)
          .resizable()
          .interpolation(.high)
          .frame(width: side, height: side)
          .clipShape(shape)
          .overlay { shape.strokeBorder(.separator, lineWidth: 0.5) }
          .accessibilityHidden(true)
        Text(engine.name)
          .textRole(.body)
      }
      .frame(minHeight: SettingsIconTile.side)
      .alignmentGuide(.listRowSeparatorLeading) { dimensions in
        dimensions[.leading] + inset
      }
      .accessibilityElement(children: .combine)
    } else {
      TileLabel(title: engine.name, systemImage: "magnifyingglass", tint: SettingsTint.blue)
    }
  }
}
#endif
