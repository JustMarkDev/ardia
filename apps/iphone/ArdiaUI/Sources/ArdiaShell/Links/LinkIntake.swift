import ArdiaDesign
import Foundation

public struct LinkIntake {
  public static let longestLink = 32 * 1024
  public static let longestQuery = 2048
  public static let longestID = 128
  public static let appScheme = AppIdentity.current.urlScheme

  let core: any CoreServices
  let signer: any LinkSigning

  public init(core: any CoreServices, signer: any LinkSigning) {
    self.core = core
    self.signer = signer
  }

  public func receive(url: URL) -> Result<ReceivedLink, LinkRefusal> {
    let text = url.absoluteString
    guard text.utf8.count <= Self.longestLink else { return .failure(.tooLong) }
    guard let components = URLComponents(string: text), let scheme = components.scheme?.lowercased() else {
      return .failure(.unsupportedScheme)
    }
    if scheme == "http" || scheme == "https" {
      return validated(text, origin: .defaultBrowser).map { ReceivedLink(link: .open($0), origin: .defaultBrowser) }
    }
    guard scheme == Self.appScheme else { return .failure(.unsupportedScheme) }
    return appLink(components)
  }

  public func receive(handoff url: URL?) -> Result<ReceivedLink, LinkRefusal> {
    guard let url else { return .failure(.badParameter) }
    let text = url.absoluteString
    guard text.utf8.count <= Self.longestLink else { return .failure(.tooLong) }
    return validated(text, origin: .handoff).map { ReceivedLink(link: .open($0), origin: .handoff) }
  }

  private func appLink(_ components: URLComponents) -> Result<ReceivedLink, LinkRefusal> {
    let items = components.queryItems ?? []
    let keys = items.filter { $0.name == "key" }.compactMap(\.value)
    let origin: LinkOrigin = keys.count == 1 && keys.first.map(signer.isSigned) == true ? .signedDeepLink : .unsignedDeepLink
    let first = { (name: String) in items.first { $0.name == name }?.value }
    switch components.host?.lowercased() {
    case "search":
      let query = first("q").map(Self.flatQuery).flatMap { $0.isEmpty ? nil : $0 }
      return .success(ReceivedLink(link: .search(query: query), origin: origin))
    case "voice":
      return .success(ReceivedLink(link: origin.actsForThePerson ? .voiceSearch : .search(query: nil), origin: origin))
    case "incognito":
      return .success(ReceivedLink(link: origin.actsForThePerson ? .incognito : .search(query: nil), origin: origin))
    case "open":
      guard let target = first("url") else { return .failure(.badParameter) }
      return validated(target, origin: origin).flatMap { url in
        url.kind == .web ? .success(ReceivedLink(link: .open(url), origin: origin)) : .failure(.badParameter)
      }
    case "tab":
      let id = components.path.split(separator: "/").first.map(String.init) ?? ""
      guard Self.isCleanID(id) else { return .failure(.badParameter) }
      return .success(ReceivedLink(link: .tab(id: id.lowercased()), origin: origin))
    case "mac-tabs":
      return .success(ReceivedLink(link: .macTabs, origin: origin))
    case "inbox":
      return .success(ReceivedLink(link: .inbox, origin: origin))
    case "downloads":
      guard components.path.isEmpty || components.path == "/", items.allSatisfy({ $0.name == "key" }) else { return .failure(.badParameter) }
      return .success(ReceivedLink(link: .downloads, origin: origin))
    default:
      return .failure(.unknownRoute)
    }
  }

  private func validated(_ text: String, origin: LinkOrigin) -> Result<ValidatedUrl, LinkRefusal> {
    do {
      let url = try core.validateExternalUrl(text, source: origin.urlSource)
      return url.kind == .web ? .success(url) : .failure(.badParameter)
    } catch {
      return .failure(.refusedUrl(error))
    }
  }

  public static func isCleanID(_ id: String) -> Bool {
    !id.isEmpty && id.utf8.count <= longestID && id.unicodeScalars.allSatisfy { $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || $0 == "-") }
  }

  public static func flatQuery(_ raw: String) -> String {
    var flat = ""
    var count = 0
    for character in raw {
      let replaced: Character = character.unicodeScalars.contains { $0.properties.generalCategory == .control || $0.properties.generalCategory == .lineSeparator || $0.properties.generalCategory == .paragraphSeparator } ? " " : character
      let width = replaced.utf16.count
      guard count + width <= longestQuery else { break }
      flat.append(replaced)
      count += width
    }
    return flat.trimmingCharacters(in: .whitespaces)
  }
}
