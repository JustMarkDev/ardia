import Foundation

public nonisolated enum BookmarkSave: Hashable, Sendable {
  case saved
  case needsSync
  case failed
}
