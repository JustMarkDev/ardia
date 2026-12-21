import ArdiaDesign
import ArdiaShell
import Observation

@Observable
public final class DeckController {
  public let source: any DeckSource
  public let deck: DeckModel
  public let transition: DeckPullTransition
  public let thumbnails: TabThumbnails

  public convenience init(app: AppModel, spaces: [DeckSpace] = [], syncOn: Bool = false, devices: [String] = [], thumbnails: TabThumbnails = TabThumbnails()) {
    self.init(app: app, source: ShellDeckSource(model: app, spaces: spaces, syncOn: syncOn, devices: devices), thumbnails: thumbnails)
  }

  public init(app: AppModel, source: any DeckSource, thumbnails: TabThumbnails = TabThumbnails()) {
    self.source = source
    deck = DeckModel(source: source, app: app)
    transition = DeckPullTransition()
    self.thumbnails = thumbnails
    if let look = source.snapshot.currentSpace?.look { app.syncedLook = look }
  }

  public func installSpaceRouting() {
    deck.app.moveTabToSpace = { [weak self] tabID, spaceID in
      guard let self, let space = source.snapshot.spaces.first(where: { $0.id == spaceID }),
        source.perform(.moveToSpace(id: tabID, spaceId: spaceID))
      else { return false }
      deck.refresh()
      deck.selectSpace(space)
      return true
    }
  }
}
