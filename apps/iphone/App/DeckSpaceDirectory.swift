import ArdiaDeck
import ArdiaShell
import Observation

@Observable
final class DeckSpaceDirectory: SpaceDirectory {
  @ObservationIgnored private let deck: DeckController

  init(deck: DeckController) {
    self.deck = deck
  }

  var spaces: [SpaceEntry] {
    deck.source.snapshot.spaces.map { SpaceEntry(id: $0.id, name: $0.name, symbol: $0.symbol, emoji: $0.emoji, look: $0.look) }
  }

  var currentSpaceID: String? { deck.source.snapshot.currentSpace?.id }

  func scope(for tabs: [CoreTab]) -> SpaceScope {
    deck.source.snapshot.spaceScope(core: tabs)
  }

  func selectSpace(id: String) {
    deck.deck.refresh()
    guard let space = deck.deck.snapshot.spaces.first(where: { $0.id == id }) else { return }
    deck.deck.selectSpace(space)
  }
}
