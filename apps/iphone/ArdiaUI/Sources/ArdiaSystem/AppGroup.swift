import ArdiaDesign
import Foundation

public nonisolated enum AppGroup {
  public static let identifier = AppIdentity.current.appGroup
  public static let outboxNotification = AppIdentity.current.identifier("share-outbox")
  public static let systemFolder = "System"

  public static var containerURL: URL? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: identifier)
  }

  public static var systemDirectory: URL? {
    containerURL.map(systemDirectory(in:))
  }

  public static func systemDirectory(in container: URL) -> URL {
    container.appending(path: systemFolder, directoryHint: .isDirectory)
  }
}
