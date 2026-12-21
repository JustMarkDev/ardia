import CryptoKit
import Foundation
import LocalAuthentication
import Security

nonisolated public enum VaultKeyProblem: Error, Hashable, Sendable {
  case passcodeRequired
  case cancelled
  case unavailable
  case keyLost
  case failed
}

nonisolated protocol PresenceKeys: Sendable {
  func prepare() async throws(VaultKeyProblem)
  func seal(_ secret: Data) async throws(VaultKeyProblem) -> Data
  func authenticate(reason: String) async throws(VaultKeyProblem)
  func open(_ sealed: Data, reason: String) async throws(VaultKeyProblem) -> Data
  func lock() async
}

nonisolated struct PresenceWindow: Hashable, Sendable {
  static let length = Duration.seconds(300)

  private var began: ContinuousClock.Instant?

  func isOpen(at now: ContinuousClock.Instant) -> Bool {
    guard let began else { return false }
    return now >= began && now - began < Self.length
  }

  mutating func begin(at now: ContinuousClock.Instant) { began = now }
  mutating func end() { began = nil }
}

actor EnclavePresenceKeys: PresenceKeys {
  static let shared = EnclavePresenceKeys()

  static let info = Data("ardia-sync-phrase/v1".utf8)
  static let suite = HPKE.Ciphersuite.P256_SHA256_AES_GCM_256
  static let encapsulatedLength = 65

  private var context: LAContext?
  private var authenticating: LAContext?
  private var lockGeneration = 0
  private var window = PresenceWindow()
  private var asking: Task<Result<Void, VaultKeyProblem>, Never>?

  func prepare() throws(VaultKeyProblem) {
    _ = try publicKey()
  }

  func seal(_ secret: Data) throws(VaultKeyProblem) -> Data {
    let recipient = try publicKey()
    do {
      var sender = try HPKE.Sender(recipientKey: recipient, ciphersuite: Self.suite, info: Self.info)
      let body = try sender.seal(secret)
      return sender.encapsulatedKey + body
    } catch {
      throw .failed
    }
  }

  func authenticate(reason: String) async throws(VaultKeyProblem) {
    _ = try await authenticated(reason: reason)
  }

  func open(_ sealed: Data, reason: String) async throws(VaultKeyProblem) -> Data {
    guard sealed.count > Self.encapsulatedLength else { throw .keyLost }
    let context = try await authenticated(reason: reason)
    let encapsulated = Data(sealed.prefix(Self.encapsulatedLength))
    let body = Data(sealed.dropFirst(Self.encapsulatedLength))
    do {
      var opener = try recipient(encapsulated: encapsulated, context: context)
      return try opener.open(body)
    } catch let problem as VaultKeyProblem {
      throw problem
    } catch let error as LAError {
      throw Self.problem(error)
    } catch {
      throw .keyLost
    }
  }

  func lock() {
    lockGeneration &+= 1
    authenticating?.invalidate()
    authenticating = nil
    context?.invalidate()
    context = nil
    window.end()
  }

  private func authenticated(reason: String) async throws(VaultKeyProblem) -> LAContext {
    if let context, window.isOpen(at: .now) { return context }
    let task: Task<Result<Void, VaultKeyProblem>, Never>
    if let asking {
      task = asking
    } else {
      task = Task { await ask(reason: reason) }
      asking = task
    }
    let result = await task.value
    if asking == task { asking = nil }
    try result.get()
    guard let context else { throw .cancelled }
    return context
  }

  private func ask(reason: String) async -> Result<Void, VaultKeyProblem> {
    lock()
    let generation = lockGeneration
    let fresh = LAContext()
    fresh.localizedFallbackTitle = ""
    authenticating = fresh
    defer { if authenticating === fresh { authenticating = nil } }
    do {
      guard try await fresh.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) else { return .failure(.cancelled) }
    } catch let error as LAError {
      return .failure(Self.problem(error))
    } catch {
      return .failure(.failed)
    }
    guard lockGeneration == generation else {
      fresh.invalidate()
      return .failure(.cancelled)
    }
    context = fresh
    window.begin(at: .now)
    return .success(())
  }

  static func problem(_ error: LAError) -> VaultKeyProblem {
    switch error.code {
    case .userCancel, .appCancel, .systemCancel, .userFallback: .cancelled
    case .passcodeNotSet: .passcodeRequired
    case .biometryLockout, .notInteractive, .biometryNotAvailable: .unavailable
    default: .failed
    }
  }

  private func publicKey() throws(VaultKeyProblem) -> P256.KeyAgreement.PublicKey {
    do {
      return try P256.KeyAgreement.PublicKey(x963Representation: try KeychainItem.presencePublicKey.read())
    } catch KeychainProblem.missing {
      return try create()
    } catch KeychainProblem.unavailable {
      throw .unavailable
    } catch {
      throw .failed
    }
  }

  private func create() throws(VaultKeyProblem) -> P256.KeyAgreement.PublicKey {
    var error: NSError?
    if !LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &error),
      error?.domain == LAErrorDomain, error?.code == LAError.Code.passcodeNotSet.rawValue
    {
      throw .passcodeRequired
    }
    KeychainItem.presenceEnclaveKey.delete()
    KeychainItem.presenceSoftwareKey.delete()
    let (privateKey, item, publicKey) = try Self.newKey()
    do {
      try item.write(privateKey)
      try KeychainItem.presencePublicKey.write(publicKey.x963Representation)
    } catch .unavailable {
      throw .unavailable
    } catch {
      throw .failed
    }
    return publicKey
  }

  private static func newKey() throws(VaultKeyProblem) -> (Data, KeychainItem, P256.KeyAgreement.PublicKey) {
    guard SecureEnclave.isAvailable else {
      let key = P256.KeyAgreement.PrivateKey()
      return (key.rawRepresentation, .presenceSoftwareKey, key.publicKey)
    }
    guard
      let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, [.privateKeyUsage, .userPresence], nil),
      let key = try? SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access)
    else { throw .failed }
    return (key.dataRepresentation, .presenceEnclaveKey, key.publicKey)
  }

  private func recipient(encapsulated: Data, context: LAContext) throws -> HPKE.Recipient {
    if let blob = try? KeychainItem.presenceEnclaveKey.read() {
      let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: blob, authenticationContext: context)
      return try HPKE.Recipient(privateKey: key, ciphersuite: Self.suite, info: Self.info, encapsulatedKey: encapsulated)
    }
    let key = try P256.KeyAgreement.PrivateKey(rawRepresentation: try read(.presenceSoftwareKey, context: context))
    return try HPKE.Recipient(privateKey: key, ciphersuite: Self.suite, info: Self.info, encapsulatedKey: encapsulated)
  }

  private func read(_ item: KeychainItem, context: LAContext?) throws(VaultKeyProblem) -> Data {
    do {
      return try item.read(context: context)
    } catch .missing {
      throw .keyLost
    } catch .denied {
      throw .cancelled
    } catch .unavailable {
      throw .unavailable
    } catch {
      throw .failed
    }
  }
}
