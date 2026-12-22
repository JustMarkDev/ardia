import Foundation
import Testing
@testable import ArdiaWeb

@Suite(.serialized) struct PageImageFetcherTests {
  func images(_ web: FakeWeb) -> PageImageFetcher {
    let route = web.route
    return PageImageFetcher {
      ResearchPageFetcher(makeProxy: { ResearchProxy(resolve: FakeWeb.names, route: route) }, onRefused: {})
    }
  }

  func load(_ address: String, from web: FakeWeb, limit: Int = 64) async throws -> Data? {
    let url = try #require(URL(string: address))
    return await images(web).bytes(at: url, limit: limit, timeout: .seconds(5)) { $0.hasPrefix("image/") }
  }

  @Test func aPublicImageLoadsThroughPublicRedirects() async throws {
    let web = try await FakeWeb()
    web.redirect("public.example/a.png", to: "http://www.public.example/b.png")
    web.image("www.public.example/b.png", "icon bytes")
    #expect(try await load("http://public.example/a.png", from: web) == Data("icon bytes".utf8))
  }

  @Test func localAddressesAreNeverReachedDirectlyByRedirectOrByName() async throws {
    let web = try await FakeWeb()
    let locals = [
      "127.0.0.1", "[::1]", "169.254.169.254", "10.1.2.3", "192.168.0.1", "100.64.0.1", "0x7f000001", "2130706433", "[::ffff:127.0.0.1]",
      "rebind.example", "mixed.example", "mapped.example", "localhost", "router", "printer.local",
    ]
    for (index, host) in locals.enumerated() {
      web.image("\(host)/a.png", "private")
      web.redirect("public.example/hop\(index)", to: "http://\(host)/a.png")
      #expect(try await load("http://\(host)/a.png", from: web) == nil, "\(host)")
      #expect(try await load("http://public.example/hop\(index)", from: web) == nil, "\(host)")
    }
    #expect(web.requested.allSatisfy { $0.hasPrefix("public.example/hop") }, "\(web.requested)")
    #expect(web.requested.count == locals.count)
  }

  @Test func aFileOverTheLimitIsRefusedWithOrWithoutADeclaredLength() async throws {
    let web = try await FakeWeb()
    web.image("public.example/fits.png", String(repeating: "x", count: 64))
    web.image("public.example/declared.png", String(repeating: "x", count: 65))
    web.image("public.example/silent.png", String(repeating: "x", count: 100_000), declaresLength: false)
    #expect(try await load("http://public.example/fits.png", from: web)?.count == 64)
    #expect(try await load("http://public.example/declared.png", from: web) == nil)
    #expect(try await load("http://public.example/silent.png", from: web) == nil)
  }

  @Test func anImageThatBreaksOffIsRefused() async throws {
    let web = try await FakeWeb()
    let head = "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nConnection: close\r\n"
    web.reply("public.example/whole.png", head + "Transfer-Encoding: chunked\r\n\r\n4\r\nicon\r\n0\r\n\r\n")
    web.reply("public.example/broken.png", head + "Transfer-Encoding: chunked\r\n\r\n4\r\nicon\r\n9\r\n by")
    web.reply("public.example/short.png", head + "Content-Length: 10\r\n\r\nicon")
    #expect(try await load("http://public.example/whole.png", from: web) == Data("icon".utf8))
    #expect(try await load("http://public.example/broken.png", from: web) == nil)
    #expect(try await load("http://public.example/short.png", from: web) == nil)
  }

  @Test(arguments: [(64, 60, true), (4, 60, false), (64, -1, false)])
  func onlyABodyReadToItsEndIsWhole(limit: Int, secondsLeft: Int, isWhole: Bool) async throws {
    let sent = Data("icon bytes".utf8)
    let bytes = AsyncStream<UInt8> { continuation in
      for byte in sent { continuation.yield(byte) }
      continuation.finish()
    }
    let answer = try await ResearchPageFetcher.read(bytes, limit: limit, deadline: .now + .seconds(secondsLeft))
    #expect(answer.isWhole == isWhole)
    #expect((answer.body == sent) == isWhole)
  }

  @Test func readerImagesMustBeImages() async throws {
    let web = try await FakeWeb()
    web.image("public.example/page", "<html>", type: "text/html")
    #expect(try await load("http://public.example/page", from: web) == nil)
  }

  @Test func aFetcherWorksAgainAfterItsLastImage() async throws {
    let web = try await FakeWeb()
    web.image("public.example/a.png", "icon bytes")
    let images = images(web)
    let url = try #require(URL(string: "http://public.example/a.png"))
    for _ in 0..<3 { #expect(await images.icon(at: url) == Data("icon bytes".utf8)) }
  }
}
