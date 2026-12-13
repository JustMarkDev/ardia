import Foundation

nonisolated public struct PageLoadingTiming: Hashable, Sendable {
  public var start = 0.22
  public var advance = 0.35
  public var creep = 7.0
  public var finish = 0.14
  public var hold = 0.12
  public var fade = 0.24

  public static let standard = PageLoadingTiming()
}

nonisolated public struct PageLoadingMotion: Hashable, Sendable {
  public enum Phase: Hashable, Sendable {
    case idle
    case loading
    case finishing
  }

  public enum Step: Hashable, Sendable {
    case rest(fill: Double, shown: Bool)
    case start(to: Double, creep: Double)
    case advance(to: Double, creep: Double)
    case resume(to: Double, creep: Double)
    case finish
  }

  public static let startShare = 0.08
  public static let creepCeiling = 0.9
  public static let creepReach = 0.3

  public private(set) var phase: Phase = .idle
  public private(set) var target: Double = 0

  public init() {}

  public static func unit(_ value: Double) -> Double {
    value.isFinite ? min(max(value, 0), 1) : 0
  }

  public static func creep(from target: Double, reduced: Bool) -> Double {
    guard !reduced, target < creepCeiling else { return target }
    return target + (creepCeiling - target) * creepReach
  }

  public static func resumed(presented: Double, to: Double, creep: Double, reduced: Bool) -> (to: Double, creep: Double) {
    let start = max(unit(presented), to)
    return (start, max(creep, Self.creep(from: start, reduced: reduced)))
  }

  public mutating func show(loading: Bool, progress: Double) -> Step {
    guard loading else {
      phase = .idle
      target = 0
      return .rest(fill: 0, shown: false)
    }
    phase = .loading
    target = max(Self.unit(progress), Self.startShare)
    return .rest(fill: target, shown: true)
  }

  public mutating func began(progress: Double, reduced: Bool) -> Step {
    if phase == .loading {
      return progressed(progress, reduced: reduced) ?? .advance(to: target, creep: Self.creep(from: target, reduced: reduced))
    }
    let wasFinishing = phase == .finishing
    phase = .loading
    target = Self.startShare
    let creep = Self.creep(from: target, reduced: reduced)
    return wasFinishing ? .resume(to: target, creep: creep) : .start(to: target, creep: creep)
  }

  public mutating func progressed(_ progress: Double, reduced: Bool) -> Step? {
    guard phase == .loading else { return nil }
    let next = Self.unit(progress)
    guard next > target else { return nil }
    target = next
    return .advance(to: target, creep: Self.creep(from: target, reduced: reduced))
  }

  public mutating func ended() -> Step? {
    guard phase == .loading else { return nil }
    phase = .finishing
    target = 1
    return .finish
  }

  public mutating func faded() {
    guard phase == .finishing else { return }
    phase = .idle
    target = 0
  }
}
