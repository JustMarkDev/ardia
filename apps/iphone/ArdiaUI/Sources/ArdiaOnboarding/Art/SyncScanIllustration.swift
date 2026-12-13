import ArdiaDesign
import SwiftUI

struct SyncScanIllustration: View {
  let isConnected: Bool

  var body: some View {
    ZStack(alignment: .bottomTrailing) {
      MacWindowSketch()
        .padding(.trailing, SyncSketch.macTrailing)
        .padding(.bottom, SyncSketch.macBottom)
      PhoneSketch(isConnected: isConnected)
    }
    .frame(width: SyncSketch.frame.width, height: SyncSketch.frame.height, alignment: .bottomTrailing)
    .dynamicTypeSize(.large)
    .accessibilityHidden(true)
  }
}
