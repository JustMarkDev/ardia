import ArdiaSystem
import Foundation

nonisolated public struct CorePaths: Hashable, Sendable {
  public let data: URL
  public let sync: URL
  public let appGroupSystem: URL?
  public let legacyExpo: LegacyExpoLocation

  public init(data: URL, sync: URL, appGroupSystem: URL?, legacyExpo: LegacyExpoLocation) {
    self.data = data
    self.sync = sync
    self.appGroupSystem = appGroupSystem
    self.legacyExpo = legacyExpo
  }

  public var legacyExpoDatabase: URL { legacyExpo.privateDatabase }

  public static func standard(fileManager: FileManager = .default) throws -> CorePaths {
    let support = try fileManager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
    let documents = try fileManager.url(for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: false)
    return CorePaths(
      data: support.appending(path: "Core", directoryHint: .isDirectory),
      sync: support.appending(path: "Sync", directoryHint: .isDirectory),
      appGroupSystem: AppGroup.systemDirectory,
      legacyExpo: LegacyExpoLocation(
        filesVisibleFolder: documents.appending(path: "SQLite", directoryHint: .isDirectory),
        privateFolder: support.appending(path: "SQLite", directoryHint: .isDirectory)
      )
    )
  }

  public static func scratch(in root: URL) -> CorePaths {
    CorePaths(
      data: root.appending(path: "Core", directoryHint: .isDirectory),
      sync: root.appending(path: "Sync", directoryHint: .isDirectory),
      appGroupSystem: root.appending(path: "Group", directoryHint: .isDirectory).appending(path: AppGroup.systemFolder, directoryHint: .isDirectory),
      legacyExpo: LegacyExpoLocation(
        filesVisibleFolder: root.appending(path: "Documents", directoryHint: .isDirectory).appending(path: "SQLite", directoryHint: .isDirectory),
        privateFolder: root.appending(path: "SQLite", directoryHint: .isDirectory)
      )
    )
  }

  public func prepare(fileManager: FileManager = .default) throws {
    let protection: [FileAttributeKey: Any] = [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]
    for directory in [data, sync] + [appGroupSystem].compactMap(\.self) {
      try fileManager.createDirectory(at: directory, withIntermediateDirectories: true, attributes: protection)
      try fileManager.setAttributes(protection, ofItemAtPath: directory.path(percentEncoded: false))
    }
    var excluded = sync
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try excluded.setResourceValues(values)
  }
}
