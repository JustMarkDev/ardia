#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import SwiftUI

nonisolated public enum DuoEntry: Hashable, Sendable {
  case browsing
  case deck
}

public struct DuoSurface<Phone: View>: View {
  let entry: DuoEntry
  let phone: Phone
  @Environment(\.screenLayout) private var layout
  @Environment(\.screenSpace) private var space

  public init(_ entry: DuoEntry, @ViewBuilder phone: () -> Phone) {
    self.entry = entry
    self.phone = phone()
  }

  public var body: some View {
    if layout.isDuo {
      DuoBrowsing(entry: entry)
    } else {
      phone
        .overlay {
          if entry == .browsing, let rail = TabRail.frame(space: space, layout: layout) {
            DuoTabRail(frame: rail)
          }
        }
    }
  }
}
#endif
