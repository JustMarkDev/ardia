import Foundation
import Observation

public protocol SettingsStorage: AnyObject, Observable {
  func value(_ key: SettingsKey) -> SettingsValue
  func set(_ key: SettingsKey, to value: SettingsValue)
}

extension SettingsStorage {
  public func resolved(_ key: SettingsKey) -> SettingsValue {
    let stored = value(key)
    return stored == .unset ? key.defaultValue : stored
  }

  public func bool(_ key: SettingsKey) -> Bool {
    if case .bool(let value) = resolved(key) { return value }
    if case .bool(let value) = key.defaultValue { return value }
    return false
  }

  public func number(_ key: SettingsKey) -> Double {
    if case .number(let value) = resolved(key), value.isFinite { return value }
    if case .number(let value) = key.defaultValue { return value }
    return 0
  }

  public func text(_ key: SettingsKey) -> String? {
    if case .text(let value) = resolved(key) { return value }
    return nil
  }

  public func choice<Choice: SettingsChoice>(_ key: SettingsKey, as type: Choice.Type = Choice.self) -> Choice {
    if let raw = text(key), let choice = Choice(rawValue: raw) { return choice }
    if case .text(let raw) = key.defaultValue, let choice = Choice(rawValue: raw) { return choice }
    return Choice.allCases[0]
  }

  public func setBool(_ key: SettingsKey, _ value: Bool) {
    set(key, to: .bool(value))
  }

  public func setChoice<Choice: SettingsChoice>(_ key: SettingsKey, _ choice: Choice) {
    set(key, to: .text(choice.rawValue))
  }
}

@Observable
public final class InMemorySettingsStorage: SettingsStorage {
  public private(set) var values: [SettingsKey: SettingsValue]
  public private(set) var writes: [SettingsKey] = []

  public init(_ values: [SettingsKey: SettingsValue] = [:]) {
    self.values = values
  }

  public func value(_ key: SettingsKey) -> SettingsValue {
    values[key] ?? .unset
  }

  public func set(_ key: SettingsKey, to value: SettingsValue) {
    values[key] = value
    writes.append(key)
  }
}
