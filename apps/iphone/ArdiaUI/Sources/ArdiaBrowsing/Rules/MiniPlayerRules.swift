import ArdiaDesign
import ArdiaShell
import ArdiaWeb

nonisolated enum MiniPlayerRules {
  static func pageID(surface: Surface, selectedID: String?) -> String? {
    surface == .browsing ? selectedID : nil
  }

  static func usesAudioControls(_ media: MediaReport) -> Bool {
    !media.isVideo && !media.inPictureInPicture
  }

  static func allowsAutomaticVideo(_ media: MediaReport?, preferences: MediaPreferences) -> Bool {
    preferences.miniPlayer && preferences.autoPictureInPicture && media?.isVideo == true
  }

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
