#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import UIKit

  struct ShareSpaceMark: View {
    let space: SystemSpace

    var body: some View {
      Circle()
        .fill(SpaceSwatch.color(for: space.color))
        .overlay {
          if let icon = space.icon, icon.count == 1 {
            Text(verbatim: icon).fixedFont(.init(size: 14, weight: .regular))
          } else if let icon = space.icon, UIImage(systemName: icon) != nil {
            Image(systemName: icon)
              .textRole(.tiny).fontWeight(.semibold)
              .foregroundStyle(.white)
          } else if let initial = ShareTargets.initial(of: space.name) {
            Text(verbatim: initial)
              .textRole(.caption).fontWeight(.semibold).fontDesign(.rounded)
              .foregroundStyle(.white)
          } else {
            Image(systemName: "square.on.square")
              .textRole(.badge)
              .foregroundStyle(.white)
          }
        }
        .dynamicTypeSize(.large)
        .padding(Spacing.scale[2])
    }
  }
#endif
