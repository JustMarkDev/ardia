#if canImport(UIKit)
import SwiftUI

public struct PageRequestPresenter: ViewModifier {
  let page: PageState

  public init(page: PageState) {
    self.page = page
  }

  @State private var text = ""
  @State private var user = ""
  @State private var password = ""

  public func body(content: Content) -> some View {
    let request = page.request
    content
      .alert(
        request?.copy.title ?? "",
        isPresented: Binding(
          get: { page.request != nil },
          set: { shown in
            guard !shown, let current = page.request, current.id == request?.id else { return }
            page.finish(current, with: .declined)
          }
        ),
        presenting: request
      ) { request in
        actions(for: request)
      } message: { request in
        if let message = request.copy.message { Text(message) }
      }
      .onChange(of: request?.id) {
        text = ""
        user = ""
        password = ""
        if let request = page.request, case .text(let value) = request.copy.field { text = value }
      }
  }

  @ViewBuilder
  private func actions(for request: PageRequest) -> some View {
    switch request.copy.field {
    case .text:
      TextField("", text: $text)
    case .credentials:
      TextField(String(localized: "User Name"), text: $user)
        .textContentType(.username)
        .textInputAutocapitalization(.never)
      SecureField(String(localized: "Password"), text: $password)
        .textContentType(.password)
    case nil:
      EmptyView()
    }
    if let cancel = request.copy.cancel {
      Button(cancel, role: .cancel) { page.finish(request, with: .declined) }
    }
    if let alternative = request.copy.alternative {
      Button(alternative) { page.finish(request, with: .viewed) }
    }
    Button(request.copy.confirm) {
      switch request.copy.field {
      case .text: page.finish(request, with: .text(text))
      case .credentials: page.finish(request, with: .credential(user: user, password: password))
      case nil: page.finish(request, with: .accepted)
      }
    }
    .keyboardShortcut(.defaultAction)
  }
}
#endif
