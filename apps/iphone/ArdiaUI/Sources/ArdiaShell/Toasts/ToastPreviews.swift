import ArdiaDesign
import SwiftUI

private struct ToastPreview: View {
  let toast: Toast
  var anchor: ToastAnchor = .barTop(fromBottom: 86)
  var keyboardHeight: CGFloat = 0
  var scheme: ColorScheme = .light

  @State private var center = ToastCenter()

  var body: some View {
    GeometryReader { proxy in
      ZStack {
        SpaceGradient(look: .defaultLook, incognito: false, dark: scheme == .dark)
        ToastHost(
          center: center,
          anchor: anchor,
          miniPlayerShowing: false,
          keyboardHeight: keyboardHeight,
          screen: CGSize(width: 402, height: 874),
          safeArea: EdgeInsets(top: 62, leading: 0, bottom: 34, trailing: 0)
        )
      }
      .frame(width: proxy.size.width, height: proxy.size.height)
    }
    .ignoresSafeArea()
    .environment(\.colorScheme, scheme)
    .onAppear {
      center.show(toast)
      center.hold()
    }
  }
}

#Preview("Toast Plain") {
  ToastPreview(toast: .copiedLink())
}

#Preview("Toast Warning") {
  ToastPreview(toast: .downloadFailed(file: "report.pdf", detail: "Check your connection and try again."))
}

#Preview("Toast Action") {
  ToastPreview(toast: Toast(key: "closed", title: "Closed 3 Tabs", systemImage: "square.on.square", action: Toast.Action(title: "Undo") {}))
}

#Preview("Toast Keyboard Up") {
  ToastPreview(toast: .copiedLink(), keyboardHeight: 336)
}

#Preview("Toast Folded Bar") {
  ToastPreview(toast: .noOpenTabs(), anchor: .barTop(fromBottom: 64))
}

#Preview("Toast Dark Long") {
  ToastPreview(toast: .unsavedChanges(), scheme: .dark)
}
