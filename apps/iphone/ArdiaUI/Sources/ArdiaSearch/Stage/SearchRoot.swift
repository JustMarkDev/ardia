import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct SearchRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.presentationNamespace) private var presentationNamespace
  @State private var rider = KeyboardRider()
  @Environment(\.searchGlassClarity) private var searchClarity
  @Environment(\.screenLayout) private var screenLayout
  @Environment(\.screenSpace) private var screenSpace

  public init() {}

  public var body: some View {
    if let session = model.shell.search {
      KeyboardRiding(
        rider: rider,
        content: SearchStage(model: model, session: session, rider: rider, commandBar: screenLayout == .wide)
          .id("\(session.anchor?.rawValue ?? "none")-\(model.searchEpoch)")
          .environment(model)
          .environment(\.haptics, model.haptics)
          .environment(\.presentationNamespace, presentationNamespace)
          .environment(\.screenSpace, screenSpace)
          .environment(\.searchGlassClarity, searchClarity)
          .chromeGlassClarity(searchClarity)
      )
      .ignoresSafeArea()
    }
  }
}
