import ArdiaDesign
import Foundation

nonisolated public struct DeckSpace: Identifiable, Hashable, Sendable {
  public var id: String
  public var name: String
  public var symbol: String?
  public var emoji: String?
  public var look: SpaceLook

  public init(id: String, name: String, symbol: String? = nil, emoji: String? = nil, look: SpaceLook) {
    self.id = id
    self.name = name
    self.symbol = symbol
    self.emoji = emoji
    self.look = look
  }
}
