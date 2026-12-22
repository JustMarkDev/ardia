import ArdiaDesign
import SwiftUI

enum HeldInsets {
  static func whileMoving(deck: DeckTransitionPhase?, pager: BarPager, safe: EdgeInsets) -> EdgeInsets? {
    let movesWithDeck = deck.map { $0 != .idle } ?? false
    return movesWithDeck || pager.isMoving || pager.isHeld ? safe : nil
  }
}
