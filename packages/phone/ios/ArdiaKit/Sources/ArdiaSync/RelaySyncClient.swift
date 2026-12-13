import CryptoKit
import Foundation

public enum RelaySyncError: Error, Equatable, Sendable {
  case invalidURL
  case unavailable
  case unauthorized
  case chainMissing
  case quotaExceeded
  case rateLimited(Int)
  case seqReused(highestSeq: Int64)
  case catchUpRequired(floorSeq: Int64, snapshotID: String?)
  case epochChanged(logEpoch: Int64)
  case invalidResponse
}

public final class RelaySyncClient: @unchecked Sendable {
  public static let defaultURL = "https://sync.ardia.dev"

  private let lock = NSLock()
  public let chainTag: String
  public let deviceID: String
  private let signingKey: Curve25519.Signing.PrivateKey
  private let session: URLSession
  private var baseURL: String
  private var logEpoch: Int64?
  private var keyEpoch: Int64 = 1
  private var clientSeqs: [String: Int64] = [:]
  private var scopeCursors: [String: Int64] = [:]
  private var inlineCache: [String: Data] = [:]
  private var streamTask: URLSessionWebSocketTask?
  private var streamStopped = false

  public struct PulledItem: Sendable {
    public let fileID: String
    public let data: Data
  }

  public struct PullResult: Sendable {
    public let items: [PulledItem]
    public let present: [String]
  }

  public init(
    baseURL: String,
    chainTag: String,
    deviceID: String,
    privateKeyData: Data? = nil,
    session: URLSession = .shared
  ) throws {
    guard Self.isAllowedURL(baseURL) else { throw RelaySyncError.invalidURL }
    self.baseURL = baseURL.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    self.chainTag = chainTag
    self.deviceID = deviceID
    if let raw = privateKeyData {
      self.signingKey = try Curve25519.Signing.PrivateKey(rawRepresentation: raw)
    } else {
      self.signingKey = Curve25519.Signing.PrivateKey()
    }
    self.session = session
  }

  public var privateKeyData: Data { signingKey.rawRepresentation }

  public var publicKeyBase64URL: String {
    Self.base64URL(signingKey.publicKey.rawRepresentation)
  }

  public var currentURL: String {
    lock.withLock { baseURL }
  }

  public static func isAllowedURL(_ raw: String) -> Bool {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    guard let parts = URLComponents(string: trimmed),
      let host = parts.host?.lowercased(), !host.isEmpty,
      parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil
    else { return false }
    switch parts.scheme?.lowercased() {
    case "https": return true
    case "http": return host == "127.0.0.1" || host == "localhost"
    default: return false
    }
  }

  public static func base64URL(_ data: Data) -> String {
    data.base64EncodedString()
      .replacingOccurrences(of: "+", with: "-")
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }

  public static func sha256Hex(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
  }

  public func bootstrap(recoverySeed: Data) async throws {
    let recoveryKey = try Curve25519.Signing.PrivateKey(rawRepresentation: recoverySeed)
    let payload: [String: Any] = [
      "device_id": deviceID,
      "ed25519_pub": publicKeyBase64URL,
      "recovery_pub": Self.base64URL(recoveryKey.publicKey.rawRepresentation),
    ]
    let body = try JSONSerialization.data(withJSONObject: payload)
    let path = "/v1/chains/\(chainTag)/bootstrap"
    let (status, data, retry) = try await signedRequest(method: "POST", path: path, query: "", body: body)
    guard (200...299).contains(status) else {
      throw classifyError(status: status, data: data, retryAfter: retry)
    }
  }

  public func recover(recoverySeed: Data) async throws {
    let recoveryKey = try Curve25519.Signing.PrivateKey(rawRepresentation: recoverySeed)
    let payload: [String: Any] = [
      "device_id": deviceID,
      "ed25519_pub": publicKeyBase64URL,
    ]
    let body = try JSONSerialization.data(withJSONObject: payload)
    let path = "/v1/chains/\(chainTag)/recover"
    let (status, data, retry) = try await signedRequest(method: "POST", path: path, query: "", body: body, signingKey: recoveryKey)
    guard (200...299).contains(status) else {
      throw classifyError(status: status, data: data, retryAfter: retry)
    }
  }

  public func hello() async throws -> [String: Any] {
    let path = "/v1/chains/\(chainTag)/hello"
    let (status, data, retry) = try await signedRequest(method: "GET", path: path, query: "", body: Data())
    guard (200...299).contains(status) else {
      throw classifyError(status: status, data: data, retryAfter: retry)
    }
    guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
      throw RelaySyncError.invalidResponse
    }
    lock.withLock {
      if let ep = (json["log_epoch"] as? NSNumber)?.int64Value {
        if let prev = logEpoch, prev != ep { scopeCursors.removeAll() }
        logEpoch = ep
      }
      if let ke = (json["key_epoch"] as? NSNumber)?.int64Value { keyEpoch = ke }
      if let advertised = json["relay_url"] as? String, Self.isAllowedURL(advertised) {
        baseURL = advertised.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
      }
      if let scopes = json["scopes"] as? [String: [String: Any]] {
        for (tag, head) in scopes {
          if let hi = (head["device_highest_seq"] as? NSNumber)?.int64Value {
            clientSeqs[tag] = max(clientSeqs[tag] ?? 0, hi)
          }
        }
      }
    }
    return json
  }

  public func push(scopeTag: String, fileID: String, sealed: Data) async throws -> Int64 {
    let (seq, ke, cursor) = lock.withLock { () -> (Int64, Int64, Int64?) in
      let next = (clientSeqs[scopeTag] ?? 0) + 1
      clientSeqs[scopeTag] = next
      return (next, keyEpoch, scopeCursors[scopeTag])
    }
    var extra: [String: String] = [
      "x-ardia-file-id": fileID,
      "x-ardia-client-seq": String(seq),
      "x-ardia-key-epoch": String(ke),
      "x-ardia-sha256": Self.sha256Hex(sealed),
    ]
    if let cursor { extra["x-ardia-cursor-seq"] = String(cursor) }
    let path = "/v1/chains/\(chainTag)/scopes/\(scopeTag)/ops"
    let (status, data, retry) = try await signedRequest(method: "POST", path: path, query: "", body: sealed, extraHeaders: extra)
    if (200...299).contains(status),
       let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
       let serverSeq = (json["server_seq"] as? NSNumber)?.int64Value
    {
      lock.withLock {
        scopeCursors[scopeTag] = max(scopeCursors[scopeTag] ?? 0, serverSeq)
      }
      return serverSeq
    }
    let err = classifyError(status: status, data: data, retryAfter: retry)
    if case .seqReused(let highest) = err {
      lock.withLock { clientSeqs[scopeTag] = highest }
    }
    throw err
  }

  public func pull(scopeTag: String, skipIDs: Set<String> = []) async throws -> PullResult {
    var since: Int64 = 0
    var epoch = lock.withLock { logEpoch }
    var items: [PulledItem] = []
    var present: [String] = []
    let path = "/v1/chains/\(chainTag)/scopes/\(scopeTag)/ops"

    while true {
      let query = epoch.map { "since=\(since)&epoch=\($0)&limit=200" } ?? "since=\(since)&limit=200"
      let (status, data, retry) = try await signedRequest(method: "GET", path: path, query: query, body: Data())
      if !(200...299).contains(status) {
        let err = classifyError(status: status, data: data, retryAfter: retry)
        switch err {
        case .epochChanged(let next):
          lock.withLock {
            logEpoch = next
            scopeCursors.removeValue(forKey: scopeTag)
          }
          epoch = next
          since = 0
          items.removeAll()
          present.removeAll()
          continue
        case .catchUpRequired(let floorSeq, let snapID):
          if let snapID {
            present.append(snapID)
            if !skipIDs.contains(snapID) {
              let bytes = try await getBlob(scopeTag: scopeTag, fileID: snapID)
              items.append(PulledItem(fileID: snapID, data: bytes))
            }
          }
          since = floorSeq
          continue
        default:
          throw err
        }
      }
      guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
        throw RelaySyncError.invalidResponse
      }
      if let ep = (json["log_epoch"] as? NSNumber)?.int64Value {
        lock.withLock { logEpoch = ep }
      }
      if let snapID = json["snapshot_id"] as? String, !snapID.isEmpty {
        present.append(snapID)
        if !skipIDs.contains(snapID), !items.contains(where: { $0.fileID == snapID }) {
          let bytes = try await getBlob(scopeTag: scopeTag, fileID: snapID)
          items.append(PulledItem(fileID: snapID, data: bytes))
        }
      }
      if let ops = json["ops"] as? [[String: Any]] {
        for op in ops {
          guard let fid = op["file_id"] as? String else { continue }
          present.append(fid)
          if let seq = (op["server_seq"] as? NSNumber)?.int64Value {
            since = max(since, seq)
          }
          if skipIDs.contains(fid) { continue }
          let cached = lock.withLock { inlineCache.removeValue(forKey: "\(scopeTag)/\(fid)") }
          let bytes: Data
          if let cached {
            bytes = cached
          } else if let b64 = op["inline_b64"] as? String, let decoded = Data(base64Encoded: b64) {
            bytes = decoded
          } else {
            bytes = try await getBlob(scopeTag: scopeTag, fileID: fid)
          }
          items.append(PulledItem(fileID: fid, data: bytes))
        }
      }
      let headSeq = (json["head_seq"] as? NSNumber)?.int64Value ?? since
      lock.withLock { scopeCursors[scopeTag] = max(headSeq, since) }
      if !(json["has_more"] as? Bool ?? false) { break }
    }
    return PullResult(items: items, present: present)
  }

  public func getBlob(scopeTag: String, fileID: String) async throws -> Data {
    let path = "/v1/chains/\(chainTag)/scopes/\(scopeTag)/blobs/\(fileID)"
    let (status, data, retry) = try await signedRequest(method: "GET", path: path, query: "", body: Data())
    guard (200...299).contains(status) else {
      throw classifyError(status: status, data: data, retryAfter: retry)
    }
    return data
  }

  public func startStream(onWake: @escaping @Sendable () -> Void) {
    stopStream()
    let base = currentURL
    let path = "/v1/chains/\(chainTag)/stream"
    let wsBase: String
    if base.hasPrefix("https://") {
      wsBase = "wss://" + base.dropFirst("https://".count)
    } else if base.hasPrefix("http://") {
      wsBase = "ws://" + base.dropFirst("http://".count)
    } else {
      return
    }
    let sessionID = UUID().uuidString
    guard let url = URL(string: "\(wsBase)\(path)?session_id=\(sessionID)&replace=true") else { return }
    let ts = Int64(Date().timeIntervalSince1970 * 1000)
    guard let sig = try? sign(method: "GET", path: path, timestampMs: ts, body: Data(), key: signingKey) else { return }
    var req = URLRequest(url: url)
    req.setValue(deviceID, forHTTPHeaderField: "x-ardia-device")
    req.setValue(String(ts), forHTTPHeaderField: "x-ardia-timestamp")
    req.setValue(sig, forHTTPHeaderField: "x-ardia-signature")
    let task = session.webSocketTask(with: req)
    lock.withLock {
      streamStopped = false
      streamTask = task
    }
    task.resume()
    receiveNext(task: task, onWake: onWake)
  }

  public func stopStream() {
    let task = lock.withLock { () -> URLSessionWebSocketTask? in
      streamStopped = true
      let old = streamTask
      streamTask = nil
      return old
    }
    task?.cancel(with: .normalClosure, reason: nil)
  }

  private func receiveNext(task: URLSessionWebSocketTask, onWake: @escaping @Sendable () -> Void) {
    task.receive { [weak self] result in
      guard let self else { return }
      let stopped = self.lock.withLock { self.streamStopped || self.streamTask !== task }
      if stopped { return }
      if case .success(let message) = result, case .string(let text) = message,
         let data = text.data(using: .utf8),
         let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
         let kind = json["type"] as? String
      {
        switch kind {
        case "op":
          if let scope = json["scope_tag"] as? String,
             let fid = json["file_id"] as? String,
             let b64 = json["inline_b64"] as? String,
             let raw = Data(base64Encoded: b64)
          {
            self.lock.withLock {
              if self.inlineCache.count < 128 {
                self.inlineCache["\(scope)/\(fid)"] = raw
              }
            }
          }
          onWake()
        case "compacted", "key_rotated", "revoked":
          onWake()
        default:
          break
        }
        self.receiveNext(task: task, onWake: onWake)
      }
    }
  }

  private func sign(
    method: String,
    path: String,
    timestampMs: Int64,
    body: Data,
    key: Curve25519.Signing.PrivateKey
  ) throws -> String {
    let canonical = "\(method)\n\(path)\n\(timestampMs)\n\(Self.sha256Hex(body))"
    let sig = try key.signature(for: Data(canonical.utf8))
    return Self.base64URL(sig)
  }

  private func signedRequest(
    method: String,
    path: String,
    query: String,
    body: Data,
    extraHeaders: [String: String] = [:],
    signingKey overrideKey: Curve25519.Signing.PrivateKey? = nil
  ) async throws -> (Int, Data, Int?) {
    let base = currentURL
    let full = query.isEmpty ? "\(base)\(path)" : "\(base)\(path)?\(query)"
    guard let url = URL(string: full) else { throw RelaySyncError.invalidURL }
    let ts = Int64(Date().timeIntervalSince1970 * 1000)
    let sig = try sign(method: method, path: path, timestampMs: ts, body: body, key: overrideKey ?? signingKey)
    var req = URLRequest(url: url)
    req.httpMethod = method
    req.timeoutInterval = 15
    req.setValue(deviceID, forHTTPHeaderField: "x-ardia-device")
    req.setValue(String(ts), forHTTPHeaderField: "x-ardia-timestamp")
    req.setValue(sig, forHTTPHeaderField: "x-ardia-signature")
    for (k, v) in extraHeaders { req.setValue(v, forHTTPHeaderField: k) }
    if method != "GET", !body.isEmpty {
      req.httpBody = body
      req.setValue("application/octet-stream", forHTTPHeaderField: "content-type")
    }
    do {
      let (data, response) = try await session.data(for: req)
      guard let http = response as? HTTPURLResponse else { throw RelaySyncError.invalidResponse }
      let retry = http.value(forHTTPHeaderField: "retry-after").flatMap(Int.init)
      return (http.statusCode, data, retry)
    } catch let err as RelaySyncError {
      throw err
    } catch {
      throw RelaySyncError.unavailable
    }
  }

  private func classifyError(status: Int, data: Data, retryAfter: Int?) -> RelaySyncError {
    let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    let code = json?["error"] as? String ?? ""
    switch (status, code) {
    case (401, _): return .unauthorized
    case (404, "chain_not_found"): return .chainMissing
    case (413, _): return .quotaExceeded
    case (429, _): return .rateLimited(retryAfter ?? 5)
    case (409, "seq_reused"):
      return .seqReused(highestSeq: (json?["highest_seq"] as? NSNumber)?.int64Value ?? 0)
    case (409, "catch_up_required"):
      return .catchUpRequired(
        floorSeq: (json?["floor_seq"] as? NSNumber)?.int64Value ?? 0,
        snapshotID: json?["snapshot_id"] as? String
      )
    case (409, "epoch_changed"):
      return .epochChanged(logEpoch: (json?["log_epoch"] as? NSNumber)?.int64Value ?? 1)
    default: return .unavailable
    }
  }
}
