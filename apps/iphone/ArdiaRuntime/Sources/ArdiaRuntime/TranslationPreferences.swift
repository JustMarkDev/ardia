import ArdiaCoreKit
import ArdiaShell
import Foundation

public final class TranslationPreferences {
  static let languageKey = "browsing.translateLanguage"
  static let confirmedKey = "browsing.translateConfirmed"

  private let defaults: UserDefaults
  private let runtime: CoreRuntime?

  public init(runtime: CoreRuntime?, defaults: UserDefaults = UserDefaults(suiteName: SiteStore.suiteName) ?? .standard) {
    self.runtime = runtime
    self.defaults = defaults
  }

  public var language: String? {
    if case .text(let code)? = runtime?.client?.settings.get(key: .translateLanguage), PageTranslation.isLanguageCode(code) { return code }
    return defaults.string(forKey: Self.languageKey).flatMap { PageTranslation.isLanguageCode($0) ? $0 : nil }
  }

  public var target: String { language ?? PageTranslation.systemLanguage() }

  public var confirmed: Bool { defaults.bool(forKey: Self.confirmedKey) }

  public func confirm() {
    if !confirmed { defaults.set(true, forKey: Self.confirmedKey) }
  }

  public func remember(_ code: String) {
    guard PageTranslation.isLanguageCode(code), code != language else { return }
    defaults.set(code, forKey: Self.languageKey)
    guard let client = runtime?.client else { return }
    Task { try? client.settings.set(key: .translateLanguage, value: .text(code)) }
  }
}
