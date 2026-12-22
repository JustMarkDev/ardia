import Foundation
import Network
import Synchronization
import Testing
import WebKit
@testable import ArdiaWeb

@Suite struct ResearchAddressPolicyTests {
  static let privateURLs = [
    "http://127.0.0.1/secret", "http://127.1/secret", "http://0x7f000001/secret", "http://0x7f.1/secret",
    "http://2130706433/secret", "http://017700000001/secret", "http://0177.0.0.1/secret", "http://0/secret",
    "http://0.0.0.0/secret", "http://[::1]/secret", "http://[::]/secret", "http://[::ffff:127.0.0.1]/secret",
    "http://[::ffff:7f00:1]/secret", "http://[::ffff:192.168.1.1]/secret", "http://[::127.0.0.1]/secret",
    "http://[64:ff9b::a9fe:a9fe]/secret", "http://[2002:c0a8:0101::]/secret", "http://169.254.169.254/latest/meta-data/",
    "http://10.0.0.1/secret", "http://172.16.0.1/secret", "http://172.31.255.255/secret", "http://192.168.1.1/secret",
    "http://100.64.0.1/secret", "http://100.127.255.255/secret", "http://224.0.0.1/secret", "http://255.255.255.255/secret",
    "http://[fc00::1]/secret", "http://[fd12:3456::1]/secret", "http://[fe80::1]/secret", "http://[ff02::1]/secret",
    "http://localhost/secret", "http://LOCALHOST./secret", "http://api.localhost/secret", "http://printer.local/secret",
    "http://metadata.google.internal/computeMetadata/v1/", "http://router.lan/secret", "http://nas.home.arpa/secret",
    "http://intranet/secret", "http://public.example:8080/secret", "https://public.example:80/secret",
    "ftp://public.example/secret", "file:///etc/hosts", "http://user:pass@public.example/",
  ]

  private static func sharedAddressTable() throws -> [String: [String]] {
    let url = URL(fileURLWithPath: #filePath)
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .appendingPathComponent("packages/phone/research-addresses.json")
    let data = try Data(contentsOf: url)
    return try JSONDecoder().decode([String: [String]].self, from: data)
  }

  @Test func refusesPrivateLoopbackLinkLocalAndLocalNames() throws {
    let table = try Self.sharedAddressTable()
    let refused = try #require(table["refused"])
    #expect(refused.count > 40)
    for text in refused {
      let url = try #require(URL(string: text), "\(text)")
      #expect(!ResearchAddressPolicy.allows(url), "\(text)")
    }
  }

  @Test func allowsPublicAddressesAndNames() throws {
    let table = try Self.sharedAddressTable()
    let allowed = try #require(table["allowed"])
    for text in allowed {
      let url = try #require(URL(string: text))
      #expect(ResearchAddressPolicy.allows(url), "\(text)")
    }
  }

  @Test func literalFormsDecodeToTheSameAddress() {
    for form in ["127.0.0.1", "127.1", "0x7f000001", "2130706433", "017700000001", "0177.0.0.1", "0x7f.0.0.1"] {
      #expect(ResearchAddressPolicy.literalAddress(form) == [127, 0, 0, 1], "\(form)")
    }
    #expect(ResearchAddressPolicy.literalAddress("256.0.0.1") == nil)
    #expect(ResearchAddressPolicy.literalAddress("example.com") == nil)
  }

  @Test func proxyRequestsParseTunnelsAndAbsoluteForms() throws {
    let auth = "Basic YXJkaWE6c2VjcmV0"
    let tunnel = try #require(ProxyRequest(head: Data("CONNECT [::1]:443 HTTP/1.1\r\nHost: [::1]:443\r\nProxy-Authorization: \(auth)\r\n\r\n".utf8), expectedAuth: auth))
    #expect(tunnel.host == "::1" && tunnel.port == 443 && tunnel.isTunnel)
    let plain = try #require(ProxyRequest(head: Data("GET http://public.example/a?b=1 HTTP/1.1\r\nHost: public.example\r\nProxy-Connection: keep-alive\r\nProxy-Authorization: \(auth)\r\n\r\n".utf8), expectedAuth: auth))
    #expect(plain.host == "public.example" && plain.port == 80 && !plain.isTunnel)
    #expect(String(decoding: plain.originHead, as: UTF8.self) == "GET /a?b=1 HTTP/1.1\r\nHost: public.example\r\nConnection: close\r\n\r\n")
    #expect(ProxyRequest(head: Data("GET /relative HTTP/1.1\r\nProxy-Authorization: \(auth)\r\n\r\n".utf8), expectedAuth: auth) == nil)
    #expect(ProxyRequest(head: Data("POST http://public.example/a HTTP/1.1\r\nHost: public.example\r\nProxy-Authorization: \(auth)\r\n\r\n".utf8), expectedAuth: auth) == nil)
    #expect(ProxyRequest(head: Data("GET http://public.example/a HTTP/1.1\r\nHost: public.example\r\n\r\n".utf8), expectedAuth: auth) == nil)
    #expect(ProxyRequest(head: Data("CONNECT [::1]:443 HTTP/1.1\r\nHost: [::1]:443\r\n\r\n".utf8), expectedAuth: auth) == nil)
  }
}

nonisolated final class FakeWeb: @unchecked Sendable {
  private let queue = DispatchQueue(label: "fake-web")
  private let listener: NWListener
  private let routes = Mutex<[String: String]>([:])
  private let seen = Mutex<[String]>([])
  private(set) var port: UInt16 = 0

  var requested: [String] { seen.withLock { $0 } }

  init() async throws {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
    listener = try NWListener(using: parameters)
    listener.newConnectionHandler = { [weak self] connection in self?.answer(connection) }
    let listener = listener
    let queue = queue
    port = try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<UInt16, any Error>) in
      let resumed = Mutex(false)
      listener.stateUpdateHandler = { state in
        switch state {
        case .ready:
          if resumed.withLock({ let was = $0; $0 = true; return !was }) { continuation.resume(returning: listener.port?.rawValue ?? 0) }
        case .failed(let error):
          if resumed.withLock({ let was = $0; $0 = true; return !was }) { continuation.resume(throwing: error) }
        default: break
        }
      }
      listener.start(queue: queue)
    }
  }

  deinit { listener.cancel() }

  static let names: ResearchProxy.Resolve = { host in
    switch host {
    case "public.example", "www.public.example": [[93, 184, 216, 34]]
    case "multi.example": [[93, 184, 216, 35], [93, 184, 216, 34]]
    case "rebind.example": [[10, 0, 0, 5]]
    case "mixed.example": [[93, 184, 216, 34], [127, 0, 0, 1]]
    case "mapped.example": [[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 168, 1, 1]]
    default: []
    }
  }

  var route: ResearchProxy.Route {
    let port = port
    return { address, _ in
      let targetPort: UInt16 = address == [93, 184, 216, 35] ? 1 : port
      return .hostPort(host: .ipv4(.loopback), port: NWEndpoint.Port(rawValue: targetPort)!)
    }
  }

  func page(_ hostAndPath: String, _ text: String) {
    let body = "<!doctype html><html><head><title>\(text)</title></head><body><article><h1>\(text)</h1>" + String(repeating: "<p>\(text) is described here in enough words to count as a readable paragraph for the reader view.</p>", count: 6) + "</article></body></html>"
    routes.withLock { $0[hostAndPath] = Self.response("200 OK", "Content-Type: text/html; charset=utf-8", body) }
  }

  func raw(_ hostAndPath: String, _ html: String) {
    routes.withLock { $0[hostAndPath] = Self.response("200 OK", "Content-Type: text/html; charset=utf-8", html) }
  }

  func image(_ hostAndPath: String, _ body: String, type: String = "image/png", declaresLength: Bool = true) {
    routes.withLock {
      $0[hostAndPath] = declaresLength
        ? Self.response("200 OK", "Content-Type: \(type)", body) : "HTTP/1.1 200 OK\r\nContent-Type: \(type)\r\nConnection: close\r\n\r\n\(body)"
    }
  }

  func reply(_ hostAndPath: String, _ response: String) {
    routes.withLock { $0[hostAndPath] = response }
  }

  func redirect(_ hostAndPath: String, to location: String) {
    routes.withLock { $0[hostAndPath] = Self.response("302 Found", "Location: \(location)", "") }
  }

  private static func response(_ status: String, _ header: String, _ body: String) -> String {
    "HTTP/1.1 \(status)\r\n\(header)\r\nContent-Length: \(Data(body.utf8).count)\r\nConnection: close\r\n\r\n\(body)"
  }

  private func answer(_ connection: NWConnection) {
    connection.start(queue: queue)
    readHead(connection, buffer: Data())
  }

  private func readHead(_ connection: NWConnection, buffer: Data) {
    connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, complete, _ in
      guard let self else { return connection.cancel() }
      var next = buffer
      if let data { next.append(data) }
      if next.count > 65536 { return connection.cancel() }
      if next.range(of: Data("\r\n\r\n".utf8)) == nil && !complete {
        return self.readHead(connection, buffer: next)
      }
      guard let head = String(data: next, encoding: .utf8) else { return connection.cancel() }
      let lines = head.components(separatedBy: "\r\n")
      let path = lines.first?.split(separator: " ").dropFirst().first.map(String.init) ?? "/"
      let host = lines.first { $0.lowercased().hasPrefix("host:") }.map { String($0.dropFirst(5)).trimmingCharacters(in: .whitespaces) } ?? ""
      let agent = lines.first { $0.lowercased().hasPrefix("user-agent:") }.map { String($0.dropFirst(11)).trimmingCharacters(in: .whitespaces) }
      if agent == ResearchPageLoader.userAgent {
        self.seen.withLock { $0.append(host + path) }
      }
      let reply = self.routes.withLock { $0[host + path] } ?? Self.response("404 Not Found", "Content-Type: text/plain", "")
      connection.send(content: Data(reply.utf8), completion: .contentProcessed { _ in connection.cancel() })
    }
  }
}

@MainActor
@Suite(.serialized) struct ResearchPageLoaderTests {
  @Test func redirectsToPrivateServicesReturnNoSourceText() async throws {
    let web = try await FakeWeb()
    for served in ["127.0.0.1/secret", "[::1]/secret", "169.254.169.254/latest/meta-data/", "10.1.2.3/secret", "192.168.0.1/secret", "rebind.example/secret", "mixed.example/secret", "mapped.example/secret"] {
      web.page(served, "Private service")
    }
    let targets = [
      "http://127.0.0.1/secret", "http://[::1]/secret", "http://169.254.169.254/latest/meta-data/", "http://10.1.2.3/secret",
      "http://192.168.0.1/secret", "http://0x7f000001/secret", "http://2130706433/secret", "http://[::ffff:127.0.0.1]/secret",
      "http://rebind.example/secret", "http://mixed.example/secret", "http://mapped.example/secret", "http://public.example:8080/secret",
    ]
    for (index, target) in targets.enumerated() { web.redirect("public.example/hop\(index)", to: target) }
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    for index in targets.indices {
      let content = await loader.read(ResearchLink(url: URL(string: "http://public.example/hop\(index)")!, title: "Hop"))
      #expect(content == nil || !(content?.text.contains("Private service") ?? false), "\(targets[index])")
      #expect(content == nil, "\(targets[index])")
      #expect(web.requested.contains("public.example/hop\(index)"), "\(targets[index])")
    }
    #expect(loader.refusedPrivateAddress)
    #expect(web.requested.allSatisfy { $0.hasPrefix("public.example/") }, "\(web.requested)")
  }

  @Test func privateFirstURLsAreRefusedBeforeLoading() async throws {
    let web = try await FakeWeb()
    web.page("192.168.1.1/admin", "Private router")
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    for text in ["http://192.168.1.1/admin", "http://rebind.example/admin", "http://localhost/admin"] {
      #expect(await loader.read(ResearchLink(url: URL(string: text)!, title: "x")) == nil, "\(text)")
    }
    #expect(web.requested.isEmpty, "\(web.requested)")
    #expect(loader.refusedPrivateAddress)
  }

  @Test func aPublicPageStillLoadsThroughItsRedirects() async throws {
    let web = try await FakeWeb()
    web.redirect("public.example/start", to: "http://www.public.example/next")
    web.redirect("www.public.example/next", to: "/article")
    web.page("www.public.example/article", "Sintra palaces")
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    let content = await loader.read(ResearchLink(url: URL(string: "http://public.example/start")!, title: "Sintra"))
    #expect(content?.text.contains("Sintra palaces") == true)
    #expect(!loader.refusedPrivateAddress)
  }

  @Test func proxyFallsBackToSecondCheckedPublicAddressWhenFirstFails() async throws {
    let web = try await FakeWeb()
    web.page("multi.example/article", "Cascais lighthouse")
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    let content = await loader.read(ResearchLink(url: URL(string: "http://multi.example/article")!, title: "Cascais"))
    #expect(content?.text.contains("Cascais lighthouse") == true)
    #expect(!loader.refusedPrivateAddress)
  }

  @Test func takeRefusedPrivateAddressConsumesTheFlagOnce() async throws {
    let web = try await FakeWeb()
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    #expect(await loader.read(ResearchLink(url: URL(string: "http://127.0.0.1/secret")!, title: "x")) == nil)
    #expect(loader.takeRefusedPrivateAddress())
    #expect(!loader.takeRefusedPrivateAddress())
  }

  @Test func inertReaderDoesNotCountInlineScriptAsArticleText() async throws {
    let web = try await FakeWeb()
    let scriptBody = String(repeating: "window.__APP_DATA__ = { items: [1, 2, 3, 4, 5] }; ", count: 16)
    web.raw("public.example/spa", "<!doctype html><html><head><title>App</title></head><body><div id=\"root\"></div><script>\(scriptBody)</script><style>body { color: red; \(String(repeating: ".a { display: block; } ", count: 20)) }</style></body></html>")
    let loader = ResearchPageLoader(resolve: FakeWeb.names, route: web.route)
    let content = await loader.read(ResearchLink(url: URL(string: "http://public.example/spa")!, title: "App"))
    #expect(content == nil || !content!.text.contains("__APP_DATA__"))
    #expect(content == nil || !content!.text.contains("display: block"))
  }

  @Test func authenticatedConnectTunnelForwardsToCheckedRouteAndRejectsUnauthenticated() async throws {
    let web = try await FakeWeb()
    web.page("public.example/tunnel", "Belem tower")
    let proxy = ResearchProxy(resolve: FakeWeb.names, route: web.route)
    let endpoint = try await proxy.start()
    defer { proxy.stop() }
    let missingAuthReply = try await Self.rawRoundTrip(to: endpoint, send: "CONNECT public.example:443 HTTP/1.1\r\nHost: public.example:443\r\n\r\n")
    #expect(missingAuthReply.hasPrefix("HTTP/1.1 407"))
    #expect(missingAuthReply.contains("Proxy-Authenticate: Basic"))
    let wrongAuthReply = try await Self.rawRoundTrip(to: endpoint, send: "CONNECT public.example:443 HTTP/1.1\r\nHost: public.example:443\r\nProxy-Authorization: Basic d3Jvbmc6d3Jvbmc=\r\n\r\n")
    #expect(wrongAuthReply.hasPrefix("HTTP/1.1 403"))
    #expect(web.requested.isEmpty)
    let authPayload = "CONNECT public.example:443 HTTP/1.1\r\nHost: public.example:443\r\nProxy-Authorization: \(proxy.authorizationHeader)\r\n\r\nGET /tunnel HTTP/1.1\r\nHost: public.example\r\nConnection: close\r\n\r\n"
    let tunnelReply = try await Self.rawRoundTrip(to: endpoint, send: authPayload)
    #expect(tunnelReply.contains("HTTP/1.1 200 Connection Established"))
    #expect(tunnelReply.contains("Belem tower"))
  }

  @Test func urlSessionConnectProxyReachesCheckedRouteWithoutFailover() async throws {
    let upstream = try await TunnelRecorder()
    let routed = Mutex<[String]>([])
    let refused = Mutex(0)
    let fetcher = ResearchPageFetcher(
      makeProxy: {
        ResearchProxy(
          resolve: FakeWeb.names,
          route: { address, port in
            routed.withLock { $0.append("\(address):\(port)") }
            return .hostPort(host: .ipv4(.loopback), port: NWEndpoint.Port(rawValue: upstream.port)!)
          },
          onRefused: { refused.withLock { $0 += 1 } }
        )
      },
      onRefused: { refused.withLock { $0 += 1 } }
    )
    defer { fetcher.stop() }
    var caught: NSError?
    do {
      _ = try await fetcher.fetch(
        URL(string: "https://public.example/tunnel")!,
        userAgent: ResearchPageLoader.userAgent,
        languages: "en-US",
        timeout: .seconds(5),
        allowsHost: { _ in true }
      )
    } catch {
      caught = error as NSError
    }
    let received = upstream.receivedBytes
    let routes = routed.withLock { $0 }
    #expect(!routes.isEmpty && routes.allSatisfy { $0 == "[93, 184, 216, 34]:443" }, "error=\(String(describing: caught))")
    #expect(received.first == 0x16, "bytes=\(received.prefix(8)) error=\(String(describing: caught))")
    let beforePrivateCount = routes.count
    do {
      _ = try await fetcher.fetch(
        URL(string: "https://rebind.example/secret")!,
        userAgent: ResearchPageLoader.userAgent,
        languages: "en-US",
        timeout: .seconds(5),
        allowsHost: { _ in true }
      )
      Issue.record("expected private rebind tunnel to fail")
    } catch {}
    #expect(routed.withLock { $0 }.count == beforePrivateCount)
    #expect(refused.withLock { $0 } >= 1)
  }

  private static func rawRoundTrip(to endpoint: NWEndpoint, send text: String) async throws -> String {
    let queue = DispatchQueue(label: "ardia.research.test.tunnel")
    let connection = NWConnection(to: endpoint, using: .tcp)
    return try await withCheckedThrowingContinuation { continuation in
      let reader = RawRoundTripReader(connection: connection, continuation: continuation)
      queue.asyncAfter(deadline: .now() + 3) { reader.finishWithBuffer() }
      connection.stateUpdateHandler = { state in
        switch state {
        case .ready:
          connection.send(content: Data(text.utf8), completion: .contentProcessed { error in
            if let error { return reader.finish(.failure(error)) }
            reader.readMore()
          })
        case .failed(let error): reader.finish(.failure(error))
        default: break
        }
      }
      connection.start(queue: queue)
    }
  }
}

nonisolated private final class RawRoundTripReader: @unchecked Sendable {
  private let connection: NWConnection
  private let lock = NSLock()
  private var continuation: CheckedContinuation<String, any Error>?
  private var buffer = Data()

  init(connection: NWConnection, continuation: CheckedContinuation<String, any Error>) {
    self.connection = connection
    self.continuation = continuation
  }

  func readMore() {
    connection.receive(minimumIncompleteLength: 1, maximumLength: 16384) { [self] data, _, complete, error in
      if let data { lock.withLock { buffer.append(data) } }
      if complete || error != nil {
        finishWithBuffer()
      } else {
        readMore()
      }
    }
  }

  func finishWithBuffer() {
    let reply = String(decoding: lock.withLock { buffer }, as: UTF8.self)
    finish(.success(reply))
  }

  func finish(_ result: Result<String, any Error>) {
    let continuation: CheckedContinuation<String, any Error>? = lock.withLock {
      defer { self.continuation = nil }
      return self.continuation
    }
    if let continuation {
      connection.cancel()
      continuation.resume(with: result)
    }
  }
}

nonisolated private final class TunnelRecorder: @unchecked Sendable {
  private let queue = DispatchQueue(label: "ardia.research.test.recorder")
  private let listener: NWListener
  private let received = Mutex<Data>(Data())
  private(set) var port: UInt16 = 0

  var receivedBytes: Data { received.withLock { $0 } }

  init() async throws {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
    listener = try NWListener(using: parameters)
    listener.newConnectionHandler = { [weak self] connection in self?.accept(connection) }
    let listener = listener
    let queue = queue
    port = try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<UInt16, any Error>) in
      let resumed = Mutex(false)
      listener.stateUpdateHandler = { state in
        switch state {
        case .ready:
          if resumed.withLock({ let was = $0; $0 = true; return !was }) { continuation.resume(returning: listener.port?.rawValue ?? 0) }
        case .failed(let error):
          if resumed.withLock({ let was = $0; $0 = true; return !was }) { continuation.resume(throwing: error) }
        default: break
        }
      }
      listener.start(queue: queue)
    }
  }

  deinit { listener.cancel() }

  private func accept(_ connection: NWConnection) {
    connection.start(queue: queue)
    connection.receive(minimumIncompleteLength: 1, maximumLength: 4096) { [weak self] data, _, _, _ in
      if let data { self?.received.withLock { $0.append(data) } }
      connection.cancel()
    }
  }
}
