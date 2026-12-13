import CoreGraphics

nonisolated enum DeckPanPhase: Hashable, Sendable {
  case began
  case changed
  case ended
  case cancelled
}

nonisolated struct DeckPanEvent: Hashable, Sendable {
  let phase: DeckPanPhase
  let start: CGPoint
  let translation: CGSize
  let velocity: CGSize
}

nonisolated enum DeckPanRule: Hashable, Sendable {
  case any
  case horizontal(activation: CGFloat)
}
