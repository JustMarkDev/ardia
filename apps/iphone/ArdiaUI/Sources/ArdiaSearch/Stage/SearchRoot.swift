import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct SearchRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.presentationNamespace) private var presentationNamespace
  @State private var rider = KeyboardRider()

  public init() {}

  public var body: some View {
    if let session = model.shell.search {
      KeyboardRiding(
        rider: rider,
        content: SearchStage(model: model, session: session, rider: rider)
          .id(session.anchor?.rawValue ?? "none")
          .environment(model)
          .environment(\.haptics, model.haptics)
          .environment(\.presentationNamespace, presentationNamespace)
      )
      .ignoresSafeArea()
    }
  }
}
