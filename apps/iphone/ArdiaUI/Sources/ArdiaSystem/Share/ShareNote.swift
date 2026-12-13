import Foundation

public nonisolated enum ShareNote: Hashable, Sendable {
  case notPaired
  case macOffline
  case noNetwork
  case refused
  case unsupported
  case couldNotSave
  case tooManyWaiting

  public init(_ status: ShareSheetModel.Status) {
    switch status {
    case .notPaired: self = .notPaired
    case .macOffline: self = .macOffline
    case .noNetwork: self = .noNetwork
    }
  }

  public init(failure: OutboxFailure?) {
    self = failure == .full ? .tooManyWaiting : .couldNotSave
  }

  public var title: LocalizedStringResource {
    switch self {
    case .notPaired: "No Mac Paired"
    case .macOffline: "Mac Offline"
    case .noNetwork: "No Network"
    case .refused: "Can’t Share This Link"
    case .unsupported: "No Web Page"
    case .couldNotSave: "Couldn’t Save"
    case .tooManyWaiting: "Too Many Waiting"
    }
  }

  public var detail: LocalizedStringResource {
    switch self {
    case .notPaired: "Turn on Sync in Ardia to send pages to your Mac."
    case .macOffline: "It sends when your Mac is back."
    case .noNetwork: "It sends when you’re online."
    case .refused: "Ardia only shares web pages."
    case .unsupported: "Share a web page or a link."
    case .couldNotSave: "Open Ardia, then try again."
    case .tooManyWaiting: "Open Ardia to send them, then try again."
    }
  }

  public var symbol: String {
    switch self {
    case .notPaired: "laptopcomputer.slash"
    case .macOffline: "moon.zzz"
    case .noNetwork: "wifi.slash"
    case .refused: "hand.raised"
    case .unsupported: "questionmark.circle"
    case .couldNotSave: "exclamationmark.triangle"
    case .tooManyWaiting: "tray.full"
    }
  }
}
