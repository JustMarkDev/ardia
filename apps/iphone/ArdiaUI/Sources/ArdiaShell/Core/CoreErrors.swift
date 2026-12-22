import Foundation

public nonisolated enum InvalidReason: Hashable, Sendable {
  case empty
  case tooLong
  case controlCharacters
  case blockedScheme
  case unsupportedScheme
  case missingHost
  case malformed
  case internalPageFromOutside
  case notAllowed
}

public nonisolated enum StorageCode: Hashable, Sendable {
  case busy
  case full
  case corrupt
  case newerSchema
  case protectedDataUnavailable
  case io
  case changeDropped
}

public nonisolated enum SyncCode: Hashable, Sendable {
  case folderUnreadable
  case chainMissing
  case wrongPhrase
  case damaged
  case newerFormat
  case notConnected
  case deadline
}

public nonisolated enum CoreError: Error, Hashable, Sendable {
  case invalidInput(field: String, reason: InvalidReason)
  case tooLarge(field: String, limit: UInt64)
  case storage(code: StorageCode)
  case sync(code: SyncCode)
  case cancelled
  case closed
  case `internal`(code: String)
}
