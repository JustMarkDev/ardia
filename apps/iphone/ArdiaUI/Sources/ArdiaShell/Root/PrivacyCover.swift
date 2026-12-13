import ArdiaDesign
import SwiftUI

struct PrivacyCover: ViewModifier {
  let model: AppModel
  @Environment(\.scenePhase) private var scenePhase

  func body(content: Content) -> some View {
    content.overlay {
      if model.hidesPrivateContent(in: scenePhase) {
        ZStack {
          IncognitoColors.panel.color
          IncognitoEyes(size: IncognitoEyes.Size.bar * 2)
            .foregroundStyle(IncognitoColors.caption.color)
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
        .transaction { $0.animation = nil }
      }
    }
  }
}

extension View {
  func privacyCover(_ model: AppModel) -> some View {
    modifier(PrivacyCover(model: model))
  }
}
