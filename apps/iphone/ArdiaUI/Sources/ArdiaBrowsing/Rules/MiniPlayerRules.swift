import ArdiaShell

nonisolated enum MiniPlayerRules {
  static func shows(mediaTabID: String?, mediaIsPrivate: Bool, selectedID: String?, viewingPrivate: Bool, covered: Bool) -> Bool {
    guard let mediaTabID, !covered, mediaIsPrivate == viewingPrivate else { return false }
    return mediaTabID != selectedID
  }

  static func admits(_ tab: CoreTab?, everySpace: Bool, scope: SpaceScope) -> Bool {
    guard let tab else { return false }
    return everySpace || scope.contains(tab)
  }

  static func viewingPrivate(surface: Surface, selectedIsPrivate: Bool?, incognito: Bool) -> Bool {
    surface == .browsing ? selectedIsPrivate ?? false : incognito
  }

  static func cardShows(dock: MiniPlayerDock) -> Bool {
    !dock.hidden && dock.fold < 0.5
  }
}
