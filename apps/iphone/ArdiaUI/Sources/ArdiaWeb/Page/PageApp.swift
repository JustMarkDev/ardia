import Foundation

nonisolated public struct PageApp: Hashable, Sendable {
  public let appID: String
  public let page: URL

  static let script = """
    const meta = document.querySelector('meta[name="apple-itunes-app"]');
    return meta ? String(meta.content).slice(0, 512) : null;
    """

  public init?(meta: String, page: URL) {
    let fields = meta.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
    guard let field = fields.first(where: { $0.lowercased().hasPrefix("app-id=") }) else { return nil }
    let id = field.dropFirst("app-id=".count)
    guard (1...12).contains(id.count), id.allSatisfy(\.isASCII), id.allSatisfy(\.isNumber) else { return nil }
    appID = String(id)
    self.page = Self.withoutFragment(page)
  }

  public var storeURL: URL? { URL(string: "https://apps.apple.com/app/id\(appID)") }

  public func isFor(_ url: URL) -> Bool { Self.withoutFragment(url) == page }

  static func withoutFragment(_ url: URL) -> URL {
    guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false), components.fragment != nil else { return url }
    components.fragment = nil
    return components.url ?? url
  }
}
