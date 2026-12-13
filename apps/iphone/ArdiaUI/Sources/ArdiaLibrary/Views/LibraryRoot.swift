#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct LibraryRoot: View {
  let route: SheetRoute

  public init(route: SheetRoute) {
    self.route = route
  }

  public var body: some View {
    switch route {
    case .archive:
      ArchiveView()
    case .library(let section):
      LibraryView(initial: section, showsPicker: true)
    case .spaces:
      SpacesSheet()
    default:
      PlaceholderSheet(route: route)
    }
  }
}
#endif
