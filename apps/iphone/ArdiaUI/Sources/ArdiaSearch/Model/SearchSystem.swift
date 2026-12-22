import Foundation
#if canImport(UIKit)
import UIKit
#endif

nonisolated public protocol SuggestionFetching: Sendable {
  func fetch(_ url: URL, limit: Int, timeout: Duration) async throws -> Data
}

nonisolated public protocol PasteboardReading: Sendable {
  @MainActor func detect() async -> PasteOffer?
  @MainActor func read() -> String?
}

nonisolated public enum SuggestionFetchError: Error {
  case insecure
  case badStatus(Int)
  case tooLarge
}

nonisolated public struct URLSessionSuggestionFetcher: SuggestionFetching {
  private let session: URLSession

  public init() {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    configuration.urlCache = nil
    configuration.httpShouldSetCookies = false
    configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
    session = URLSession(configuration: configuration)
  }

  public func fetch(_ url: URL, limit: Int, timeout: Duration) async throws -> Data {
    guard url.scheme == "https" else { throw SuggestionFetchError.insecure }
    var request = URLRequest(url: url)
    request.timeoutInterval = Double(timeout.components.seconds)
    let (bytes, response) = try await session.bytes(for: request)
    guard let http = response as? HTTPURLResponse else { throw SuggestionFetchError.badStatus(0) }
    guard http.statusCode == 200 else { throw SuggestionFetchError.badStatus(http.statusCode) }
    if http.expectedContentLength > Int64(limit) { throw SuggestionFetchError.tooLarge }
    var data = Data()
    data.reserveCapacity(min(Int(max(http.expectedContentLength, 0)), limit))
    for try await byte in bytes {
      if data.count >= limit { throw SuggestionFetchError.tooLarge }
      data.append(byte)
    }
    return data
  }
}

nonisolated public struct SystemPasteboard: PasteboardReading {
  public init() {}

  @MainActor
  public func detect() async -> PasteOffer? {
    #if canImport(UIKit)
    let pasteboard = UIPasteboard.general
    guard pasteboard.hasStrings || pasteboard.hasURLs else { return nil }
    let patterns = (try? await pasteboard.detectedPatterns(for: [\.probableWebURL])) ?? []
    return patterns.contains(\.probableWebURL) ? .link : .text
    #else
    return nil
    #endif
  }

  @MainActor
  public func read() -> String? {
    #if canImport(UIKit)
    UIPasteboard.general.url?.absoluteString ?? UIPasteboard.general.string
    #else
    nil
    #endif
  }
}

nonisolated public struct NoPasteboard: PasteboardReading {
  public init() {}
  @MainActor public func detect() async -> PasteOffer? { nil }
  @MainActor public func read() -> String? { nil }
}
