import AppIntents
import Foundation

public nonisolated struct SearchControlIntent: AppIntent {
  public static let title: LocalizedStringResource = "Search"
  public static let isDiscoverable = false
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.search(query: nil))
    return .result()
  }
}

public nonisolated struct VoiceSearchControlIntent: AppIntent {
  public static let title: LocalizedStringResource = "Voice Search"
  public static let isDiscoverable = false
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.voiceSearch)
    return .result()
  }
}

public nonisolated struct IncognitoControlIntent: AppIntent {
  public static let title: LocalizedStringResource = "New Incognito Tab"
  public static let isDiscoverable = false
  public static let supportedModes: IntentModes = .foreground

  public init() {}

  @MainActor
  public func perform() async throws -> some IntentResult {
    SystemLinkCenter.shared.deliver(.incognito)
    return .result()
  }
}

public struct OpenWebsiteControlIntent: ControlConfigurationIntent {
  public static let title: LocalizedStringResource = "Open Website"
  public static let isDiscoverable = false
  public static let supportedModes: IntentModes = .foreground

  @Parameter(title: "Website")
  public var website: String?

  public init() {}

  public init(website: String?) {
    self.website = website
  }

  public nonisolated var host: String? { website.flatMap(Self.address).flatMap(WebLink.host(of:)) }

  public nonisolated static func address(_ typed: String) -> String? {
    let trimmed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, trimmed.utf8.count <= LinkRules.longestLink else { return nil }
    if let clean = WebLink.clean(trimmed) { return clean }
    guard !trimmed.contains(":"), !trimmed.contains(" "), trimmed.contains(".") else { return nil }
    return WebLink.clean("https://" + trimmed)
  }

  @MainActor
  public func perform() async throws -> some IntentResult {
    guard let address = website.flatMap(Self.address) else { throw IntentFailure.notWebPage }
    SystemLinkCenter.shared.deliver(.open(url: address))
    return .result()
  }
}
