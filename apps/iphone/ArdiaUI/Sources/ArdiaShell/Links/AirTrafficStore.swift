import Foundation
import Observation

@Observable
public final class AirTrafficStore {
  nonisolated public static let mostRules = 100
  nonisolated public static let defaultsKey = "ardia.airTraffic.rules"

  public private(set) var rules: [AirTrafficRule]
  @ObservationIgnored public let matcher: any AirTrafficMatching
  @ObservationIgnored private let defaults: UserDefaults

  public init(defaults: UserDefaults = .standard, matcher: any AirTrafficMatching = SimpleAirTrafficMatcher()) {
    self.defaults = defaults
    self.matcher = matcher
    rules = Self.load(from: defaults)
  }

  public var canAdd: Bool { rules.count < Self.mostRules }

  @discardableResult
  public func add(_ rule: AirTrafficRule) -> Bool {
    guard canAdd, !rules.contains(where: { $0.id == rule.id }) else { return false }
    rules.append(rule)
    save()
    return true
  }

  @discardableResult
  public func update(_ rule: AirTrafficRule) -> Bool {
    guard let index = rules.firstIndex(where: { $0.id == rule.id }) else { return false }
    guard rules[index] != rule else { return true }
    rules[index] = rule
    save()
    return true
  }

  public func setEnabled(id: String, _ enabled: Bool) {
    guard let index = rules.firstIndex(where: { $0.id == id }), rules[index].enabled != enabled else { return }
    rules[index].enabled = enabled
    save()
  }

  public func remove(ids: Set<String>) {
    let before = rules.count
    rules.removeAll { ids.contains($0.id) }
    if rules.count != before { save() }
  }

  public func remove(atOffsets offsets: IndexSet) {
    remove(ids: Set(offsets.compactMap { rules.indices.contains($0) ? rules[$0].id : nil }))
  }

  public func move(fromOffsets source: IndexSet, toOffset destination: Int) {
    let valid = IndexSet(source.filter { rules.indices.contains($0) })
    guard !valid.isEmpty else { return }
    let moving = valid.map { rules[$0] }
    var rest = rules.enumerated().filter { !valid.contains($0.offset) }.map(\.element)
    let landing = min(max(destination - valid.count(in: 0..<min(max(destination, 0), rules.count)), 0), rest.count)
    rest.insert(contentsOf: moving, at: landing)
    guard rest != rules else { return }
    rules = rest
    save()
  }

  public func problem(with condition: AirTrafficCondition) -> String? {
    matcher.problem(with: condition)
  }

  public func target(for href: String) -> AirTrafficTarget? {
    guard let id = matcher.firstMatch(in: rules, href: href) else { return nil }
    return rules.first { $0.id == id }?.target
  }

  private func save() {
    guard let data = try? JSONEncoder().encode(rules) else { return }
    defaults.set(data, forKey: Self.defaultsKey)
  }

  static func load(from defaults: UserDefaults) -> [AirTrafficRule] {
    guard let data = defaults.data(forKey: defaultsKey), let rules = try? JSONDecoder().decode([AirTrafficRule].self, from: data) else { return [] }
    var seen = Set<String>()
    return Array(rules.filter { seen.insert($0.id).inserted }.prefix(mostRules))
  }
}
