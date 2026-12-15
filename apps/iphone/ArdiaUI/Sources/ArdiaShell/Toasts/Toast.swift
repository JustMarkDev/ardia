import ArdiaDesign
import Foundation

public struct Toast: Identifiable, Equatable {
  public enum Tone: Hashable, Sendable {
    case neutral
    case warning
  }

  public enum Length: Hashable, Sendable {
    case standard
    case long

    public var duration: Duration {
      switch self {
      case .standard: .milliseconds(2400)
      case .long: .milliseconds(3200)
      }
    }
  }

  public struct Action: Equatable {
    public let title: String
    public let perform: () -> Void

    public init(title: String, perform: @escaping () -> Void) {
      self.title = title
      self.perform = perform
    }

    public static func == (lhs: Action, rhs: Action) -> Bool { lhs.title == rhs.title }
  }

  public static let actionDuration: Duration = .seconds(5)

  public let key: String
  public var title: String
  public var detail: String?
  public var systemImage: String
  public var tone: Tone
  public var length: Length
  public var action: Action?
  public var outcome: HapticEvent?

  public var id: String { key }

  public init(
    key: String,
    title: String,
    detail: String? = nil,
    systemImage: String = "checkmark",
    tone: Tone = .neutral,
    length: Length = .standard,
    action: Action? = nil,
    outcome: HapticEvent? = nil
  ) {
    self.key = key
    self.title = title
    self.detail = detail
    self.systemImage = tone == .warning ? "exclamationmark.triangle.fill" : systemImage
    self.tone = tone
    self.length = length
    self.action = action
    self.outcome = outcome
  }

  public var duration: Duration { action == nil ? length.duration : Self.actionDuration }

  public var announcement: String {
    [title, detail].compactMap(\.self).joined(separator: ", ")
  }
}

extension Toast {
  public static func copiedLink() -> Toast {
    Toast(key: "copied", title: "Copied Link", systemImage: "link", outcome: .success)
  }

  public static func unsavedChanges() -> Toast {
    Toast(key: "unsaved", title: "Your latest tab changes aren’t saved yet. Ardia keeps trying.", tone: .warning, length: .long, outcome: .warning)
  }

  public static func noOpenTabs() -> Toast {
    Toast(key: "no-open-tabs", title: "No Open Tabs", systemImage: "square.on.square")
  }

  public static func spaceUnavailable() -> Toast {
    Toast(key: "space-unavailable", title: "Couldn’t find that Space", detail: "Opened here instead. Check your Air Traffic rules.", tone: .warning, length: .long, outcome: .warning)
  }

  public static func downloadFailed(file: String, detail: String) -> Toast {
    Toast(key: "download-failed:" + file, title: "Couldn’t download \(file)", detail: detail, tone: .warning, length: .long, outcome: .error)
  }
}
