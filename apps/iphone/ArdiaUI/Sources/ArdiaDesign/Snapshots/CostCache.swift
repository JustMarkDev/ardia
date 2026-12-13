import Foundation

nonisolated public struct CostCache<Value> {
  public let limit: Int
  public private(set) var totalCost = 0
  private var values: [String: Value] = [:]
  private var costs: [String: Int] = [:]
  private var order: [String] = []

  public init(limit: Int) {
    self.limit = max(limit, 0)
  }

  public var keys: [String] { order }

  public var count: Int { values.count }

  public mutating func value(for key: String) -> Value? {
    guard let value = values[key] else { return nil }
    touch(key)
    return value
  }

  public func peek(_ key: String) -> Value? {
    values[key]
  }

  @discardableResult
  public mutating func insert(_ value: Value, for key: String, cost: Int) -> [String] {
    let cost = max(cost, 0)
    guard cost <= limit else {
      remove(key)
      return []
    }
    totalCost += cost - (costs.updateValue(cost, forKey: key) ?? 0)
    values[key] = value
    touch(key)
    var evicted: [String] = []
    while totalCost > limit, let oldest = order.first, oldest != key {
      remove(oldest)
      evicted.append(oldest)
    }
    return evicted
  }

  @discardableResult
  public mutating func remove(_ key: String) -> Value? {
    guard let value = values.removeValue(forKey: key) else { return nil }
    totalCost -= costs.removeValue(forKey: key) ?? 0
    order.removeAll { $0 == key }
    return value
  }

  @discardableResult
  public mutating func removeAll(where shouldRemove: (String) -> Bool) -> [String] {
    let doomed = order.filter(shouldRemove)
    for key in doomed { remove(key) }
    return doomed
  }

  private mutating func touch(_ key: String) {
    if let index = order.firstIndex(of: key) { order.remove(at: index) }
    order.append(key)
  }
}

extension CostCache: Sendable where Value: Sendable {}
