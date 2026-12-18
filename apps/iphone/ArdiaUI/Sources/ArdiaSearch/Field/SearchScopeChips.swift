import ArdiaDesign
import ArdiaShell
import SwiftUI

nonisolated public enum SearchScopeLook {
  public static let longestName = 18

  public static func shortName(_ name: String) -> String {
    let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard trimmed.count > longestName else { return trimmed }
    return String(trimmed.prefix(longestName - 1)).trimmingCharacters(in: .whitespaces) + "…"
  }

  public static func symbol(for kind: OmniboxScopeKind) -> String {
    switch kind {
    case .site: "globe"
    case .history: "clock.arrow.circlepath"
    case .engine, .provider: "magnifyingglass"
    }
  }

  public static func offerTitle(_ scope: OmniboxScope) -> String {
    String(localized: "Search \(shortName(scope.name))")
  }

  public static func leaveLabel(_ scope: OmniboxScope) -> String {
    String(localized: "Stop Searching \(scope.name)")
  }
}

struct SearchScopePill: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let scope: OmniboxScope
  let incognito: Bool
  let accent: Color
  let leave: () -> Void

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    Button(action: leave) {
      HStack(spacing: Spacing.hairline) {
        Image(systemName: SearchScopeLook.symbol(for: scope.kind))
          .foregroundStyle(accent)
        Text(SearchScopeLook.shortName(scope.name))
          .lineLimit(1)
          .foregroundStyle(SearchInk.color(SearchInk.primary, scheme: scheme, incognito: incognito))
        Image(systemName: "xmark")
          .imageScale(.small)
          .foregroundStyle(SearchInk.color(SearchInk.tertiary, scheme: scheme, incognito: incognito))
      }
      .fixedFont(.pillHost)
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.hairline)
      .background(Capsule().fill(SemanticColor.rest.color))
      .frame(minHeight: HitTarget.minimum)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .fixedSize()
    .accessibilityLabel(SearchScopeLook.leaveLabel(scope))
    .accessibilityValue(scope.name)
    .transition(reduceMotion ? AnyTransition.opacity : .opacity.combined(with: .scale(scale: 0.9, anchor: .leading)))
  }
}

struct SearchScopeOffer: View {
  let scope: OmniboxScope
  let incognito: Bool
  let accept: () -> Void

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    Button(action: accept) {
      HStack(spacing: Spacing.hairline) {
        Image(systemName: "arrow.right.to.line")
          .imageScale(.small)
        Text(SearchScopeLook.offerTitle(scope))
          .lineLimit(1)
      }
      .fixedFont(.pillHost)
      .foregroundStyle(SearchInk.color(SearchInk.secondary, scheme: scheme, incognito: incognito))
      .padding(.horizontal, Spacing.tight)
      .padding(.vertical, Spacing.hairline)
      .background(Capsule().strokeBorder(SemanticColor.border.color))
      .frame(minHeight: HitTarget.minimum)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .fixedSize()
    .accessibilityLabel(SearchScopeLook.offerTitle(scope))
    .accessibilityHint(String(localized: "Searches only this site."))
    .transition(.opacity)
  }
}
