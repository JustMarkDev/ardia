nonisolated enum MiniPlayerRules {
  static func shows(mediaTabID: String?, mediaIsPrivate: Bool, selectedID: String?, viewingPrivate: Bool, covered: Bool) -> Bool {
    guard let mediaTabID, !covered, mediaIsPrivate == viewingPrivate else { return false }
    return mediaTabID != selectedID
  }
}
