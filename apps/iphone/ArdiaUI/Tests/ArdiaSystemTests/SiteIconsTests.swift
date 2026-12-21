import ArdiaIntegration
import Foundation
import Synchronization
import Testing

struct SiteIconsTests {
  @Test func preparingMoreHostsThanTheCacheHoldsHandsBackEveryIconWithoutRenderingTwice() async {
    let renders = Mutex(0)
    let icons = SiteIcons { url in
      renders.withLock { $0 += 1 }
      return Data(url.utf8)
    }
    let urls = (0..<(SiteIcons.cacheLimit + 44)).map { "https://site\($0).example/page" }

    let rendered = await icons.prepare(urls + urls)

    #expect(renders.withLock { $0 } == urls.count)
    #expect(urls.allSatisfy { rendered.icon(for: $0) == Data($0.utf8) })
    #expect(icons.cachedIcon(for: urls[0]) == nil)
    #expect(icons.cachedIcon(for: urls[urls.count - 1]) == Data(urls[urls.count - 1].utf8))
  }
}
