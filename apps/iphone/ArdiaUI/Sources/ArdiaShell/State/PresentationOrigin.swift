import ArdiaDesign

nonisolated public struct PresentationOrigin: Hashable, Sendable {
  public let presentation: ShellState.Presentation
  public let source: PresentationSourceID

  func isShowing(in shell: ShellState) -> Bool {
    switch presentation {
    case .sheet(let route): shell.sheet == route || shell.pending == presentation
    case .cover(let route): shell.cover == route || shell.pending == presentation
    }
  }
}

nonisolated extension ShellEvent {
  var opensSearch: Bool {
    if case .openSearch = self { return true }
    return false
  }

  var endsPresentation: Bool {
    switch self {
    case .sheetDismissed, .coverDismissed: true
    default: false
    }
  }
}
