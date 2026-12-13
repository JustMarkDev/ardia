import ArdiaSystem
import Foundation

public final class SpaceFocus {
  static let pendingKey = "focus.space.pending"
  static let previousKey = "focus.space.previous"
  static let activeKey = "focus.space.active"

  private let defaults: UserDefaults

  public init(defaults: UserDefaults = .standard) {
    self.defaults = defaults
  }

  public var activeSpace: String? {
    defaults.string(forKey: Self.activeKey).flatMap(IntentInput.spaceID)
  }

  public func focusChanged(to spaceID: String?) {
    let clean = spaceID.flatMap(IntentInput.spaceID)
    guard spaceID == nil || clean != nil, clean != activeSpace else { return }
    defaults.set(clean, forKey: Self.activeKey)
    defaults.set(clean ?? "", forKey: Self.pendingKey)
  }

  public func apply(using hooks: SpaceHooks?) {
    guard let pending = defaults.string(forKey: Self.pendingKey), let hooks else { return }
    defaults.removeObject(forKey: Self.pendingKey)
    let known = Set(hooks.spaces().map(\.id))
    if let target = IntentInput.spaceID(pending) {
      if defaults.string(forKey: Self.previousKey) == nil, let current = hooks.current() { defaults.set(current, forKey: Self.previousKey) }
      if known.contains(target) { _ = hooks.select(target) }
      return
    }
    guard let previous = defaults.string(forKey: Self.previousKey).flatMap(IntentInput.spaceID) else { return }
    defaults.removeObject(forKey: Self.previousKey)
    if known.contains(previous) { _ = hooks.select(previous) }
  }
}
