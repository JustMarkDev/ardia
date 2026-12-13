import SwiftUI

nonisolated public enum PresentationSourceID: String, Hashable, Sendable {
  case pageMenu
  case settings
  case spaces
  case downloads
  case voice
  case reader
}

nonisolated extension EnvironmentValues {
  @Entry public var presentationNamespace: Namespace.ID?
}

extension View {
  public func presentationSource(_ id: PresentationSourceID) -> some View {
    modifier(PresentationSourceModifier(id: id))
  }
}

private struct PresentationSourceModifier: ViewModifier {
  let id: PresentationSourceID

  @Environment(\.presentationNamespace) private var namespace

  func body(content: Content) -> some View {
    if let namespace {
      content.matchedTransitionSource(id: id, in: namespace)
    } else {
      content
    }
  }
}
