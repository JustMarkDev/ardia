import Foundation
import Network

nonisolated public final class ResearchProxy: @unchecked Sendable {
  public typealias Resolve = @Sendable (String) -> [[UInt8]]
  public typealias Route = @Sendable ([UInt8], UInt16) -> NWEndpoint

  static let headLimit = 16 * 1024
  static let headTimeout: TimeInterval = 5
  public static let defaultConnectTimeout: TimeInterval = 8
  static let username = "ardia"

  public let secret: String
  let authorizationHeader: String
  private let queue = DispatchQueue(label: "ardia.research.proxy")
  private let resolve: Resolve
  private let route: Route
  private let connectTimeout: TimeInterval
  private let onRefused: @Sendable () -> Void
  private var listener: NWListener?
  private var stopped = false
  private var connections: [ObjectIdentifier: NWConnection] = [:]

  public init(
    resolve: @escaping Resolve = ResearchProxy.systemResolve,
    route: @escaping Route = ResearchProxy.directRoute,
    connectTimeout: TimeInterval = ResearchProxy.defaultConnectTimeout,
    onRefused: @escaping @Sendable () -> Void = {}
  ) {
    let secret = UUID().uuidString.replacingOccurrences(of: "-", with: "") + UUID().uuidString.replacingOccurrences(of: "-", with: "")
    self.secret = secret
    self.authorizationHeader = "Basic " + Data("\(Self.username):\(secret)".utf8).base64EncodedString()
    self.resolve = resolve
    self.route = route
    self.connectTimeout = connectTimeout
    self.onRefused = onRefused
  }

  deinit {
    listener?.cancel()
    for connection in connections.values { connection.cancel() }
  }

  public func start(timeout: Duration = .seconds(3)) async throws -> NWEndpoint {
    if queue.sync(execute: { stopped }) { throw CancellationError() }
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
    let listener = try NWListener(using: parameters)
    listener.newConnectionHandler = { [weak self] client in self?.accept(client) }
    let port: NWEndpoint.Port = try await withCheckedThrowingContinuation { continuation in
      let once = Once()
      listener.stateUpdateHandler = { state in
        switch state {
        case .ready: if let port = listener.port, once.take() { continuation.resume(returning: port) }
        case .failed(let error): if once.take() { continuation.resume(throwing: error) }
        case .cancelled: if once.take() { continuation.resume(throwing: CancellationError()) }
        default: break
        }
      }
      queue.async { self.listener = listener }
      listener.start(queue: queue)
      let seconds = Double(timeout.components.seconds) + Double(timeout.components.attoseconds) / 1e18
      queue.asyncAfter(deadline: .now() + seconds) {
        if once.take() {
          listener.cancel()
          continuation.resume(throwing: CancellationError())
        }
      }
    }
    return .hostPort(host: .ipv4(.loopback), port: port)
  }

  public func stop() {
    queue.async { [self] in
      stopped = true
      listener?.cancel()
      listener = nil
      for connection in connections.values { connection.cancel() }
      connections.removeAll()
    }
  }

  private func track(_ connection: NWConnection) {
    connections[ObjectIdentifier(connection)] = connection
  }

  private func forget(_ connection: NWConnection) {
    connections[ObjectIdentifier(connection)] = nil
    connection.cancel()
  }

  private func accept(_ client: NWConnection) {
    track(client)
    let headDone = Once()
    client.stateUpdateHandler = { [weak self] state in
      switch state {
      case .failed, .cancelled:
        _ = headDone.take()
        if let self { self.queue.async { self.forget(client) } }
      default: break
      }
    }
    client.start(queue: queue)
    queue.asyncAfter(deadline: .now() + Self.headTimeout) { [weak self, weak client] in
      guard let self, let client, headDone.take() else { return }
      self.forget(client)
    }
    readHead(client, buffered: Data(), headDone: headDone)
  }

  private func readHead(_ client: NWConnection, buffered: Data, headDone: Once) {
    client.receive(minimumIncompleteLength: 1, maximumLength: Self.headLimit) { [weak self] data, _, complete, error in
      guard let self else { return }
      var head = buffered
      if let data { head.append(data) }
      if let end = head.range(of: Data("\r\n\r\n".utf8)) {
        guard headDone.take() else { return }
        self.serve(client, head: head[..<end.upperBound], rest: head[end.upperBound...])
      } else if error != nil || complete || head.count > Self.headLimit {
        _ = headDone.take()
        self.forget(client)
      } else {
        self.readHead(client, buffered: head, headDone: headDone)
      }
    }
  }

  private func serve(_ client: NWConnection, head: Data, rest: Data) {
    guard !stopped else { return refuse(client, counted: false) }
    guard let request = ProxyRequest(head: head, expectedAuth: authorizationHeader) else {
      if ProxyRequest.missingTunnelAuth(head: head) { return challenge(client) }
      return refuse(client, counted: false)
    }
    let portAllowed = request.isTunnel ? (request.port == 443 || request.port == 80) : request.port == 80
    guard portAllowed, ResearchAddressPolicy.allowsHost(request.host) else { return refuse(client) }
    let resolve = resolve
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let addresses = ResearchAddressPolicy.literalAddress(request.host).map { [$0] } ?? resolve(request.host)
      let checked = !addresses.isEmpty && addresses.allSatisfy(ResearchAddressPolicy.isPublic)
      guard let self else { return }
      self.queue.async {
        guard !self.stopped else { return self.forget(client) }
        guard !addresses.isEmpty else { return self.refuse(client, counted: false) }
        guard checked, !addresses.isEmpty else { return self.refuse(client) }
        self.connect(client, trying: addresses, index: 0, deadline: .now() + self.connectTimeout, request: request, rest: rest)
      }
    }
  }

  private func connect(_ client: NWConnection, trying addresses: [[UInt8]], index: Int, deadline: DispatchTime, request: ProxyRequest, rest: Data) {
    let now = DispatchTime.now().uptimeNanoseconds
    guard !stopped, index < addresses.count, now < deadline.uptimeNanoseconds else {
      sendBadGateway(client)
      return
    }
    let remainingNanos = deadline.uptimeNanoseconds - now
    let remainingCount = UInt64(addresses.count - index)
    let attemptNanos = index + 1 < addresses.count ? max(1, remainingNanos / remainingCount) : remainingNanos
    let attemptDeadline = DispatchTime(uptimeNanoseconds: now + attemptNanos)
    let endpoint = route(addresses[index], request.port)
    let parameters = NWParameters.tcp
    if let options = parameters.defaultProtocolStack.transportProtocol as? NWProtocolTCP.Options {
      let seconds = max(1, Int(ceil(Double(attemptNanos) / 1_000_000_000)))
      options.connectionTimeout = min(max(1, Int(ceil(connectTimeout))), seconds)
    }
    parameters.preferNoProxies = true
    let upstream = NWConnection(to: endpoint, using: parameters)
    track(upstream)
    let once = Once()
    queue.asyncAfter(deadline: attemptDeadline) { [weak self, weak upstream] in
      guard let self, let upstream, once.take() else { return }
      self.forget(upstream)
      if index + 1 < addresses.count, !self.stopped, DispatchTime.now() < deadline {
        self.connect(client, trying: addresses, index: index + 1, deadline: deadline, request: request, rest: rest)
      } else {
        self.sendBadGateway(client)
      }
    }
    upstream.stateUpdateHandler = { [weak self] state in
      guard let self else { return }
      switch state {
      case .ready:
        guard once.take() else { return }
        if request.isTunnel {
          client.send(content: Data("HTTP/1.1 200 Connection Established\r\n\r\n".utf8), completion: .contentProcessed { _ in })
          if !rest.isEmpty { upstream.send(content: rest, completion: .contentProcessed { _ in }) }
        } else {
          upstream.send(content: request.originHead + rest, completion: .contentProcessed { _ in })
        }
        self.pipe(from: client, to: upstream)
        self.pipe(from: upstream, to: client)
      case .failed, .waiting:
        if once.take() {
          self.forget(upstream)
          if index + 1 < addresses.count, !self.stopped, DispatchTime.now() < deadline {
            self.connect(client, trying: addresses, index: index + 1, deadline: deadline, request: request, rest: rest)
          } else {
            self.sendBadGateway(client)
          }
        } else {
          self.forget(upstream)
        }
      case .cancelled:
        self.forget(upstream)
        if !once.isTaken {
          self.forget(client)
        }
      default: break
      }
    }
    upstream.start(queue: queue)
  }

  private func sendBadGateway(_ client: NWConnection) {
    client.send(content: Data("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8), completion: .contentProcessed { [weak self] _ in
      if let self { self.queue.async { self.forget(client) } }
    })
  }

  private func pipe(from source: NWConnection, to sink: NWConnection) {
    source.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) { [weak self] data, _, complete, error in
      guard let self else { return }
      if let data, !data.isEmpty {
        sink.send(content: data, completion: .contentProcessed { [weak self] sendError in
          guard let self else { return }
          if sendError != nil { return self.close(source, sink) }
          if complete || error != nil { return self.close(source, sink) }
          self.pipe(from: source, to: sink)
        })
      } else if complete || error != nil {
        self.close(source, sink)
      } else {
        self.pipe(from: source, to: sink)
      }
    }
  }

  private func close(_ first: NWConnection, _ second: NWConnection) {
    forget(first)
    forget(second)
  }

  private func challenge(_ client: NWConnection) {
    client.send(
      content: Data("HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"\(Self.username)\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8),
      completion: .contentProcessed { [weak self] _ in
        if let self { self.queue.async { self.forget(client) } }
      }
    )
  }

  private func refuse(_ client: NWConnection, counted: Bool = true) {
    if counted { onRefused() }
    client.send(content: Data("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8), completion: .contentProcessed { [weak self] _ in
      if let self { self.queue.async { self.forget(client) } }
    })
  }

  public static let systemResolve: Resolve = { host in
    var hints = addrinfo()
    hints.ai_family = AF_UNSPEC
    hints.ai_socktype = SOCK_STREAM
    var list: UnsafeMutablePointer<addrinfo>?
    guard getaddrinfo(host, nil, &hints, &list) == 0, let first = list else { return [] }
    defer { freeaddrinfo(first) }
    var addresses: [[UInt8]] = []
    for entry in sequence(first: first, next: { $0.pointee.ai_next }) {
      guard let raw = entry.pointee.ai_addr else { continue }
      switch Int32(raw.pointee.sa_family) {
      case AF_INET:
        let address = raw.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr }
        addresses.append(withUnsafeBytes(of: address) { Array($0) })
      case AF_INET6:
        let address = raw.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee.sin6_addr }
        addresses.append(withUnsafeBytes(of: address) { Array($0) })
      default:
        addresses.append([])
      }
    }
    return addresses
  }

  public static let directRoute: Route = { address, port in
    let host: NWEndpoint.Host = address.count == 4 ? .ipv4(IPv4Address(Data(address))!) : .ipv6(IPv6Address(Data(address))!)
    return .hostPort(host: host, port: NWEndpoint.Port(rawValue: port)!)
  }
}

nonisolated struct ProxyRequest {
  let host: String
  let port: UInt16
  let isTunnel: Bool
  let originHead: Data

  init?(head: Data, expectedAuth: String? = nil) {
    guard let text = String(data: head, encoding: .isoLatin1) else { return nil }
    var lines = text.components(separatedBy: "\r\n")
    let parts = lines.first?.split(separator: " ", omittingEmptySubsequences: false) ?? []
    guard parts.count == 3, parts[2].hasPrefix("HTTP/1.") else { return nil }
    if let expectedAuth {
      let auth = lines.dropFirst().first { $0.lowercased().hasPrefix("proxy-authorization:") }
        .map { String($0.dropFirst("proxy-authorization:".count)).trimmingCharacters(in: .whitespaces) }
      guard auth == expectedAuth else { return nil }
    }
    let method = String(parts[0])
    let target = String(parts[1])
    if method == "CONNECT" {
      guard let (host, port) = Self.authority(target) else { return nil }
      self.host = host
      self.port = port
      isTunnel = true
      originHead = Data()
      return
    }
    guard method == "GET" else { return nil }
    guard let url = URL(string: target), url.scheme?.lowercased() == "http", let host = url.host(percentEncoded: false), url.user == nil, url.password == nil else { return nil }
    self.host = host
    port = UInt16(exactly: url.port ?? 80) ?? 0
    isTunnel = false
    var path = url.path(percentEncoded: true)
    if path.isEmpty { path = "/" }
    if let query = url.query(percentEncoded: true) { path += "?" + query }
    lines[0] = "\(method) \(path) \(parts[2])"
    lines = lines.filter { line in
      let name = line.split(separator: ":", maxSplits: 1).first?.lowercased() ?? ""
      return name != "proxy-connection" && name != "connection" && name != "proxy-authorization"
    }
    guard let blank = lines.firstIndex(of: "") else { return nil }
    lines.insert("Connection: close", at: blank)
    originHead = Data(lines.joined(separator: "\r\n").utf8)
  }

  static func missingTunnelAuth(head: Data) -> Bool {
    guard let text = String(data: head, encoding: .isoLatin1) else { return false }
    let lines = text.components(separatedBy: "\r\n")
    let parts = lines.first?.split(separator: " ", omittingEmptySubsequences: false) ?? []
    guard parts.count == 3, parts[0] == "CONNECT", parts[2].hasPrefix("HTTP/1.") else { return false }
    return !lines.dropFirst().contains { $0.lowercased().hasPrefix("proxy-authorization:") }
  }

  static func authority(_ target: String) -> (String, UInt16)? {
    guard let colon = target.lastIndex(of: ":"), let port = UInt16(target[target.index(after: colon)...]) else { return nil }
    var host = String(target[..<colon])
    if host.hasPrefix("["), host.hasSuffix("]") { host = String(host.dropFirst().dropLast()) }
    guard !host.isEmpty else { return nil }
    return (host, port)
  }
}

nonisolated private final class Once: @unchecked Sendable {
  private let lock = NSLock()
  private var taken = false

  var isTaken: Bool { lock.withLock { taken } }

  func take() -> Bool {
    lock.withLock {
      if taken { return false }
      taken = true
      return true
    }
  }
}
