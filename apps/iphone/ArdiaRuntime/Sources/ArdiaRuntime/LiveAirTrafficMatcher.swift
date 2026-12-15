import ArdiaCoreKit
import ArdiaShell
import Foundation

public nonisolated struct LiveAirTrafficMatcher: AirTrafficMatching {
  public init() {}

  public func firstMatch(in rules: [AirTrafficRule], href: String) -> String? {
    matchAirTrafficRule(rules: rules.prefix(AirTrafficStore.mostRules).map(Self.rule), href: href)
  }

  public func problem(with condition: AirTrafficCondition) -> String? {
    linkRuleProblem(condition: Self.condition(condition))
  }

  static func rule(_ rule: AirTrafficRule) -> LinkRule {
    LinkRule(id: rule.id, enabled: rule.enabled, condition: condition(rule.condition))
  }

  static func condition(_ condition: AirTrafficCondition) -> LinkRuleCondition {
    switch condition {
    case .anyLink: .any
    case .site(let host): .site(host: host.trimmingCharacters(in: .whitespacesAndNewlines))
    case .pattern(let pattern): .pattern(pattern: pattern.trimmingCharacters(in: .whitespacesAndNewlines))
    case .contains(let text): .contains(text: text)
    case .equals(let text): .equals(text: text)
    }
  }
}
