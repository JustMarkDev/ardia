import Observation

@MainActor
public protocol DeckSource: AnyObject, Observable {
  var snapshot: DeckSnapshot { get }
  @discardableResult func perform(_ action: DeckAction) -> Bool
  func lastClosedCount() -> Int
  func currentID(for id: String) -> String
}
