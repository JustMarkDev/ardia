import Foundation
import Network
import Synchronization

nonisolated public struct ResearchPage: Sendable, Equatable {
  public var url: URL
  public var html: String
}

nonisolated final class ResearchPageFetcher: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  static let maximumBytes = 2 * 1024 * 1024
  static let maximumRedirects = 10
  static let proxyStartTimeout: Duration = .seconds(3)
  static let crossOriginDropped = ["Authorization", "Cookie", "Proxy-Authorization"]

  private struct RunningRoute: Sendable {
    let proxy: ResearchProxy
    let endpoint: NWEndpoint
    let session: URLSession
  }

  struct Answer: Sendable {
    let url: URL
    let charset: String?
    let body: Data
    let isWhole: Bool
  }

  fileprivate struct RawResponse: Sendable {
    let statusCode: Int
    let headers: [String: String]
    let body: Data
    let isWhole: Bool
  }

  private let makeProxy: @Sendable () -> ResearchProxy
  private let onRefused: @Sendable () -> Void
  private let lock = NSLock()
  private var running: RunningRoute?
  private var starting: Task<RunningRoute?, Never>?
  private var generation: UInt64 = 0

  init(makeProxy: @escaping @Sendable () -> ResearchProxy, onRefused: @escaping @Sendable () -> Void) {
    self.makeProxy = makeProxy
    self.onRefused = onRefused
  }

  func stop() {
    let (route, pending) = lock.withLock {
      self.generation &+= 1
      defer { self.running = nil; self.starting = nil }
      return (self.running, self.starting)
    }
    pending?.cancel()
    route?.session.invalidateAndCancel()
    route?.proxy.stop()
  }

  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }

  func fetch(_ url: URL, userAgent: String, languages: String, timeout: Duration, allowsHost: @Sendable (String) async -> Bool) async throws -> ResearchPage? {
    let headers = ["User-Agent": userAgent, "Accept-Language": languages, "Accept": "text/html,application/xhtml+xml"]
    let answer = try await exchange(
      url, headers: headers, limit: Self.maximumBytes, timeout: timeout, allowsHost: allowsHost, admits: { $0.isEmpty || $0.contains("html") })
    return answer.map { ResearchPage(url: $0.url, html: Self.decode($0.body, charset: $0.charset)) }
  }

  func exchange(
    _ url: URL, headers firstHeaders: [String: String], limit: Int, timeout: Duration, allowsHost: @Sendable (String) async -> Bool,
    admits: @Sendable (String) -> Bool
  ) async throws -> Answer? {
    guard let route = await routedSession() else { return nil }
    let deadline = ContinuousClock.now + timeout
    var current = url
    var headers = firstHeaders
    for _ in 0...Self.maximumRedirects {
      guard ResearchAddressPolicy.allows(current) else {
        onRefused()
        return nil
      }
      guard let host = current.host(percentEncoded: false), await allowsHost(host) else { return nil }
      let remaining = deadline - ContinuousClock.now
      guard remaining > .zero else { return nil }
      if current.scheme?.lowercased() == "http" {
        guard let response = await fetchPlainHTTP(current, headers: headers, route: route, limit: limit, deadline: deadline) else { return nil }
        if [301, 302, 303, 307, 308].contains(response.statusCode), let location = response.headers["location"] {
          guard let next = URL(string: location, relativeTo: current)?.absoluteURL else { return nil }
          if !Self.sameOrigin(current, next) { for name in Self.crossOriginDropped { headers[name] = nil } }
          current = next
          continue
        }
        let contentType = (response.headers["content-type"] ?? "").lowercased()
        guard (200...299).contains(response.statusCode), admits(contentType) else { return nil }
        return Answer(url: current, charset: Self.charset(from: contentType), body: response.body, isWhole: response.isWhole)
      }
      var request = URLRequest(url: current, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: remaining.researchInterval)
      request.httpMethod = "GET"
      request.httpShouldHandleCookies = false
      for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
      let (bytes, response) = try await route.session.bytes(for: request)
      guard let http = response as? HTTPURLResponse else { return nil }
      if [301, 302, 303, 307, 308].contains(http.statusCode), let location = http.value(forHTTPHeaderField: "Location") {
        bytes.task.cancel()
        guard let next = URL(string: location, relativeTo: current)?.absoluteURL else { return nil }
        if !Self.sameOrigin(current, next) { for name in Self.crossOriginDropped { headers[name] = nil } }
        current = next
        continue
      }
      let type = (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
      guard (200...299).contains(http.statusCode), admits(type) else {
        bytes.task.cancel()
        return nil
      }
      let (data, isWhole) = try await Self.read(bytes, limit: limit, deadline: deadline)
      bytes.task.cancel()
      return Answer(url: http.url ?? current, charset: http.textEncodingName, body: data, isWhole: isWhole)
    }
    return nil
  }

  static func read<Bytes: AsyncSequence>(
    _ bytes: Bytes, limit: Int, deadline: ContinuousClock.Instant
  ) async throws -> (body: Data, isWhole: Bool) where Bytes.Element == UInt8 {
    var data = Data()
    data.reserveCapacity(64 * 1024)
    for try await byte in bytes {
      data.append(byte)
      if data.count >= limit || ContinuousClock.now > deadline { return (data, false) }
    }
    return (data, true)
  }

  static func decode(_ data: Data, charset: String?) -> String {
    if let charset {
      let encoding = CFStringConvertIANACharSetNameToEncoding(charset as CFString)
      if encoding != kCFStringEncodingInvalidId, let text = String(data: data, encoding: String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(encoding))) {
        return text
      }
    }
    return String(decoding: data, as: UTF8.self)
  }

  static func charset(from contentType: String) -> String? {
    for part in contentType.split(separator: ";").dropFirst() {
      let trimmed = part.trimmingCharacters(in: .whitespaces)
      if trimmed.lowercased().hasPrefix("charset=") {
        let value = trimmed.dropFirst("charset=".count).trimmingCharacters(in: CharacterSet(charactersIn: "\"' "))
        if !value.isEmpty { return value }
      }
    }
    return nil
  }

  static func sameOrigin(_ first: URL, _ second: URL) -> Bool {
    first.scheme?.lowercased() == second.scheme?.lowercased() && first.host()?.lowercased() == second.host()?.lowercased() && first.port == second.port
  }

  private func fetchPlainHTTP(_ url: URL, headers: [String: String], route: RunningRoute, limit: Int, deadline: ContinuousClock.Instant) async -> RawResponse? {
    guard let host = url.host(percentEncoded: true) else { return nil }
    let remaining = deadline - ContinuousClock.now
    guard remaining > .zero else { return nil }
    var requestLines = [
      "GET \(url.absoluteString) HTTP/1.1",
      "Host: \(host)",
      "Proxy-Authorization: \(route.proxy.authorizationHeader)",
      "Accept-Encoding: identity",
      "Connection: close",
    ]
    for (name, value) in headers {
      let lower = name.lowercased()
      if lower == "host" || lower == "connection" || lower == "proxy-authorization" || lower == "accept-encoding" { continue }
      requestLines.append("\(name): \(value)")
    }
    let payload = Data((requestLines.joined(separator: "\r\n") + "\r\n\r\n").utf8)
    let parameters = NWParameters.tcp
    parameters.preferNoProxies = true
    let connection = NWConnection(to: route.endpoint, using: parameters)
    let queue = DispatchQueue(label: "ardia.research.http")
    let timeoutSeconds = max(0.05, remaining.researchInterval)
    return await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        let state = HTTPReadState(limit: limit, continuation: continuation)
        queue.asyncAfter(deadline: .now() + timeoutSeconds) {
          state.finish(nil, connection: connection)
        }
        connection.stateUpdateHandler = { connState in
          switch connState {
          case .ready:
            connection.send(content: payload, completion: .contentProcessed { error in
              if error != nil { return state.finish(nil, connection: connection) }
              Self.receiveHTTP(connection, state: state)
            })
          case .failed, .cancelled:
            state.finish(nil, connection: connection)
          default: break
          }
        }
        connection.start(queue: queue)
      }
    } onCancel: {
      connection.cancel()
    }
  }

  private static func receiveHTTP(_ connection: NWConnection, state: HTTPReadState) {
    connection.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) { data, _, complete, error in
      if let data, !data.isEmpty { state.append(data) }
      if state.done {
        state.finish(Self.parseHTTPResponse(state.buffer, limit: state.limit, ended: false), connection: connection)
        return
      }
      if complete || error != nil {
        state.finish(Self.parseHTTPResponse(state.buffer, limit: state.limit, ended: error == nil), connection: connection)
        return
      }
      Self.receiveHTTP(connection, state: state)
    }
  }

  private static func parseHTTPResponse(_ raw: Data, limit: Int, ended: Bool) -> RawResponse? {
    let delimiter = Data("\r\n\r\n".utf8)
    var offset = raw.startIndex
    var statusCode = 0
    var headers: [String: String] = [:]
    var bodyStart = raw.startIndex
    for _ in 0..<8 {
      guard let split = raw[offset...].range(of: delimiter) else { return nil }
      guard let headText = String(data: raw[offset..<split.lowerBound], encoding: .isoLatin1) else { return nil }
      let lines = headText.components(separatedBy: "\r\n")
      guard let statusLine = lines.first else { return nil }
      let statusParts = statusLine.split(separator: " ", maxSplits: 2)
      guard statusParts.count >= 2, statusParts[0].hasPrefix("HTTP/1."), let code = Int(statusParts[1]) else { return nil }
      statusCode = code
      bodyStart = split.upperBound
      if (100...199).contains(code) {
        offset = split.upperBound
        continue
      }
      headers = [:]
      for line in lines.dropFirst() {
        guard let colon = line.firstIndex(of: ":") else { continue }
        let name = line[..<colon].trimmingCharacters(in: .whitespaces).lowercased()
        let value = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
        if headers[name] == nil { headers[name] = value }
      }
      break
    }
    if (100...199).contains(statusCode) { return nil }
    let bodyData = Data(raw[bodyStart...])
    let body: Data
    let isWhole: Bool
    if headers["transfer-encoding"]?.lowercased().contains("chunked") == true {
      (body, isWhole) = decodeChunked(bodyData, limit: limit)
    } else if let lengthText = headers["content-length"], let length = Int(lengthText), length >= 0 {
      if length <= limit && bodyData.count < length { return nil }
      body = Data(bodyData.prefix(min(length, limit)))
      isWhole = length <= limit
    } else {
      body = Data(bodyData.prefix(limit))
      isWhole = ended && bodyData.count <= limit
    }
    return RawResponse(statusCode: statusCode, headers: headers, body: body, isWhole: isWhole)
  }

  private static func decodeChunked(_ data: Data, limit: Int) -> (body: Data, isWhole: Bool) {
    var result = Data()
    var cursor = data.startIndex
    let crlf = Data("\r\n".utf8)
    while cursor < data.endIndex, result.count < limit {
      guard let lineEnd = data[cursor...].range(of: crlf) else { break }
      guard let sizeLine = String(data: data[cursor..<lineEnd.lowerBound], encoding: .ascii) else { break }
      let hex = sizeLine.split(separator: ";", maxSplits: 1).first?.trimmingCharacters(in: .whitespaces) ?? ""
      guard let chunkSize = Int(hex, radix: 16), chunkSize >= 0 else { break }
      if chunkSize == 0 { return (result, true) }
      let chunkStart = lineEnd.upperBound
      let chunkEnd = data.index(chunkStart, offsetBy: min(chunkSize, data.distance(from: chunkStart, to: data.endIndex)))
      let remaining = limit - result.count
      result.append(data[chunkStart..<data.index(chunkStart, offsetBy: min(remaining, data.distance(from: chunkStart, to: chunkEnd)))])
      cursor = chunkEnd
      if data[cursor...].starts(with: crlf) { cursor = data.index(cursor, offsetBy: 2) } else { break }
    }
    return (result, false)
  }

  private func routedSession() async -> RunningRoute? {
    let task: Task<RunningRoute?, Never> = lock.withLock {
      if let starting { return starting }
      let myGeneration = generation
      let makeProxy = makeProxy
      let made = Task { [weak self] () -> RunningRoute? in
        let proxy = makeProxy()
        let endpoint = try? await proxy.start(timeout: Self.proxyStartTimeout)
        guard let endpoint, let self, !Task.isCancelled else {
          proxy.stop()
          self?.lock.withLock {
            if self?.generation == myGeneration { self?.starting = nil }
          }
          return nil
        }
        let configuration = URLSessionConfiguration.ephemeral
        var route = ProxyConfiguration(httpCONNECTProxy: endpoint)
        route.applyCredential(username: ResearchProxy.username, password: proxy.secret)
        route.allowFailover = false
        configuration.proxyConfigurations = [route]
        configuration.httpCookieAcceptPolicy = .never
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
        let running = RunningRoute(proxy: proxy, endpoint: endpoint, session: session)
        let kept = self.lock.withLock { () -> Bool in
          guard self.generation == myGeneration, self.starting != nil else { return false }
          self.running = running
          return true
        }
        if !kept {
          session.invalidateAndCancel()
          proxy.stop()
          return nil
        }
        return running
      }
      starting = made
      return made
    }
    return await task.value
  }
}

nonisolated private final class HTTPReadState: Sendable {
  private struct State {
    var continuation: CheckedContinuation<ResearchPageFetcher.RawResponse?, Never>?
    var data = Data()
    var finished = false
  }

  private let state: Mutex<State>
  let limit: Int

  init(limit: Int, continuation: CheckedContinuation<ResearchPageFetcher.RawResponse?, Never>) {
    self.limit = limit
    state = Mutex(State(continuation: continuation))
  }

  var buffer: Data { state.withLock { $0.data } }

  var done: Bool {
    state.withLock { $0.data.count >= limit + ResearchProxy.headLimit }
  }

  func append(_ chunk: Data) {
    state.withLock { state in
      let cap = limit + ResearchProxy.headLimit
      if state.data.count < cap {
        state.data.append(chunk.prefix(cap - state.data.count))
      }
    }
  }

  func finish(_ response: ResearchPageFetcher.RawResponse?, connection: NWConnection) {
    let continuation: CheckedContinuation<ResearchPageFetcher.RawResponse?, Never>? = state.withLock { state in
      guard !state.finished else { return nil }
      state.finished = true
      defer { state.continuation = nil }
      return state.continuation
    }
    if let continuation {
      connection.cancel()
      continuation.resume(returning: response)
    }
  }
}

nonisolated extension Duration {
  fileprivate var researchInterval: TimeInterval {
    let parts = components
    return TimeInterval(parts.seconds) + TimeInterval(parts.attoseconds) / 1e18
  }
}
