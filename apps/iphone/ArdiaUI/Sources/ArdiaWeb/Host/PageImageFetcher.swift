import ArdiaDesign
import CoreGraphics
import Foundation
import Synchronization

nonisolated public final class PageImageFetcher: Sendable {
  public static let largestIcon = FaviconLoader.largestFile
  public static let largestPicture = 8 * 1024 * 1024
  static let iconTimeout: Duration = .seconds(6)
  static let pictureTimeout: Duration = .seconds(10)

  private struct State {
    var fetcher: ResearchPageFetcher?
    var running = 0
  }

  private let makeFetcher: @Sendable () -> ResearchPageFetcher
  private let state = Mutex(State())

  public convenience init() {
    self.init { ResearchPageFetcher(makeProxy: { ResearchProxy() }, onRefused: {}) }
  }

  init(makeFetcher: @escaping @Sendable () -> ResearchPageFetcher) {
    self.makeFetcher = makeFetcher
  }

  public func icon(at url: URL) async -> Data? {
    await bytes(at: url, limit: Self.largestIcon, timeout: Self.iconTimeout) { _ in true }
  }

  public func picture(at url: URL, widest: Int) async -> CGImage? {
    let bytes = await bytes(at: url, limit: Self.largestPicture, timeout: Self.pictureTimeout) { $0.hasPrefix("image/") }
    guard let bytes else { return nil }
    return await WebImage.decode(bytes, shownSide: widest, largestSide: WebImage.largestPictureSide)
  }

  func bytes(at url: URL, limit: Int, timeout: Duration, admits: @Sendable (String) -> Bool) async -> Data? {
    let fetcher = state.withLock { state in
      let fetcher = state.fetcher ?? makeFetcher()
      state.fetcher = fetcher
      state.running += 1
      return fetcher
    }
    defer { finished() }
    let headers = ["User-Agent": Self.userAgent, "Accept": "image/*"]
    let answer = try? await fetcher.exchange(url, headers: headers, limit: limit + 1, timeout: timeout, allowsHost: { _ in true }, admits: admits)
    guard let answer, answer.isWhole, !answer.body.isEmpty, answer.body.count <= limit else { return nil }
    return answer.body
  }

  private func finished() {
    let idle = state.withLock { state -> ResearchPageFetcher? in
      state.running -= 1
      guard state.running == 0 else { return nil }
      defer { state.fetcher = nil }
      return state.fetcher
    }
    idle?.stop()
  }

  static let userAgent = "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1"
}
