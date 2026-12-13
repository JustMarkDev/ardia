import Foundation

public nonisolated enum OpenFallback: Hashable, Sendable, CaseIterable {
  case noWebPage
  case opensLater
  case couldNotOpen
  case tooManyWaiting

  public var message: LocalizedStringResource {
    switch self {
    case .noWebPage: "There’s no web page to open."
    case .opensLater: "This page opens the next time you open Ardia."
    case .couldNotOpen: "Couldn’t open Ardia."
    case .tooManyWaiting: "Too many pages are waiting. Open Ardia to send them, then try again."
    }
  }
}
