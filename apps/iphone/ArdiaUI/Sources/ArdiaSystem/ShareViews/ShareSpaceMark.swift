#if os(iOS)
  import SwiftUI
  import UIKit

  struct ShareSpaceMark: View {
    let space: SystemSpace

    var body: some View {
      Circle()
        .fill(SpaceSwatch.color(for: space.color))
        .overlay {
          if let icon = space.icon, icon.count == 1 {
            Text(verbatim: icon).font(.system(size: 14))
          } else if let icon = space.icon, UIImage(systemName: icon) != nil {
            Image(systemName: icon)
              .font(.system(size: 12, weight: .semibold))
              .foregroundStyle(.white)
          } else if let initial = ShareTargets.initial(of: space.name) {
            Text(verbatim: initial)
              .font(.system(size: 13, weight: .semibold, design: .rounded))
              .foregroundStyle(.white)
          } else {
            Image(systemName: "square.on.square")
              .font(.system(size: 11, weight: .semibold))
              .foregroundStyle(.white)
          }
        }
        .padding(2)
    }
  }
#endif
