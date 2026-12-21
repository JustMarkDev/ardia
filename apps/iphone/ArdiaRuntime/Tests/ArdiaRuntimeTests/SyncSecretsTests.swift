import ArdiaCoreKit
import CryptoKit
import Foundation
import Synchronization
import Testing
@testable import ArdiaRuntime

@Suite("Sync phrase behind Face ID")
struct SyncSecretsTests {
  final class Items: SecretItems, Sendable {
    struct Stored: Sendable {
      var items: [KeychainItem: Data] = [:]
      var failing: Set<KeychainItem> = []
      var locked = false
    }

    let state = Mutex(Stored())

    func read(_ item: KeychainItem) throws(KeychainProblem) -> Data {
      let result: Result<Data, KeychainProblem> = state.withLock { stored in
        if stored.locked { return .failure(.unavailable) }
        guard let data = stored.items[item] else { return .failure(.missing) }
        return .success(data)
      }
      return try result.get()
    }

    func write(_ data: Data, to item: KeychainItem) throws(KeychainProblem) {
      let problem: KeychainProblem? = state.withLock { stored in
        if stored.locked { return .unavailable }
        if stored.failing.contains(item) { return .failed(errSecIO) }
        stored.items[item] = data
        return nil
      }
      if let problem { throw problem }
    }

    func delete(_ item: KeychainItem) {
      state.withLock { _ = $0.items.removeValue(forKey: item) }
    }

    func accounts(in service: String) throws(KeychainProblem) -> [String] {
      let result: Result<[String], KeychainProblem> = state.withLock { stored in
        if stored.locked { return .failure(.unavailable) }
        return .success(Array(Set(stored.items.keys.filter { $0.service == service }.map(\.account))).sorted())
      }
      return try result.get()
    }

    subscript(item: KeychainItem) -> Data? {
      state.withLock { $0.items[item] }
    }
  }

  actor Keys: PresenceKeys {
    var key = SymmetricKey(size: .bits256)
    var passcodeSet = true
    var answer: VaultKeyProblem?
    var sealProblem: VaultKeyProblem?

    func set(passcodeSet: Bool) { self.passcodeSet = passcodeSet }
    func set(answer: VaultKeyProblem?) { self.answer = answer }
    func set(sealProblem: VaultKeyProblem?) { self.sealProblem = sealProblem }
    func replaceKey() { key = SymmetricKey(size: .bits256) }

    func prepare() throws(VaultKeyProblem) {
      guard passcodeSet else { throw .passcodeRequired }
    }

    func seal(_ secret: Data) throws(VaultKeyProblem) -> Data {
      try prepare()
      if let sealProblem { throw sealProblem }
      guard let sealed = try? ChaChaPoly.seal(secret, using: key).combined else { throw .failed }
      return sealed
    }

    func authenticate(reason: String) throws(VaultKeyProblem) {
      if let answer { throw answer }
    }

    func open(_ sealed: Data, reason: String) throws(VaultKeyProblem) -> Data {
      try authenticate(reason: reason)
      guard let box = try? ChaChaPoly.SealedBox(combined: sealed), let opened = try? ChaChaPoly.open(box, using: key) else {
        throw .keyLost
      }
      return opened
    }

    func lock() {}
  }

  let device = "phoneaaaaaaaaaaaaaaaaaaaaa"
  let entropy = Data((0..<32).map { UInt8($0) })
  let items = Items()
  let keys = Keys()

  var secrets: SyncSecrets {
    SyncSecrets(items: items, keys: keys, materialOf: { try syncMaterialOf(entropy: $0) })
  }

  var legacy: KeychainItem { .syncEntropy(deviceId: device) }
  var sealed: KeychainItem { .sealedSyncEntropy(deviceId: device) }
  var material: KeychainItem { .syncMaterial(deviceId: device) }

  func derived(_ entropy: Data) throws -> Data { try syncMaterialOf(entropy: entropy) }

  @Test("An existing phone's phrase moves behind Face ID, and sync starts from material that can't open passwords")
  func migrates() async throws {
    try items.write(entropy, to: legacy)
    #expect(await secrets.migrate(deviceId: device) == .moved)
    #expect(items[legacy] == nil)
    #expect(items[material] == (try derived(entropy)))
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
    #expect(await secrets.migrate(deviceId: device) == .nothing)
  }

  @Test("A migration cut short keeps the readable phrase and finishes on the next launch", arguments: [true, false])
  func interrupted(failSealed: Bool) async throws {
    try items.write(entropy, to: legacy)
    items.state.withLock { $0.failing = [failSealed ? sealed : material] }
    #expect(await secrets.migrate(deviceId: device) == .unsaved(.failed(errSecIO)))
    #expect(items[legacy] == entropy)
    #expect(try secrets.startSecret(deviceId: device) == entropy)
    items.state.withLock { $0.failing = [] }
    #expect(await secrets.migrate(deviceId: device) == .moved)
    #expect(items[legacy] == nil)
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
  }

  @Test("A locked phone leaves the phrase where it is")
  func lockedLaunch() async throws {
    try items.write(entropy, to: legacy)
    items.state.withLock { $0.locked = true }
    #expect(await secrets.migrate(deviceId: device) == .unsaved(.unavailable))
    items.state.withLock { $0.locked = false }
    #expect(items[legacy] == entropy)
  }

  @Test("Without a passcode the phrase stays readable so sync keeps working")
  func noPasscode() async throws {
    await keys.set(passcodeSet: false)
    try items.write(entropy, to: legacy)
    #expect(await secrets.migrate(deviceId: device) == .kept(.passcodeRequired))
    #expect(items[legacy] == entropy)
    #expect(try secrets.startSecret(deviceId: device) == entropy)
    try await secrets.save(entropy: entropy, deviceId: "otheraaaaaaaaaaaaaaaaaaaaa")
    #expect(items[.syncEntropy(deviceId: "otheraaaaaaaaaaaaaaaaaaaaa")] == entropy)
    await keys.set(passcodeSet: true)
    #expect(await secrets.migrate(deviceId: device) == .moved)
  }

  @Test("A new pairing never writes the readable phrase")
  func newPairing() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    #expect(items[legacy] == nil)
    #expect(items[sealed] != nil)
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
  }

  @Test("A new pairing that can't reach the Face ID key fails instead of writing the readable phrase", arguments: [VaultKeyProblem.failed, .unavailable])
  func pairingSealFails(problem: VaultKeyProblem) async throws {
    await keys.set(sealProblem: problem)
    await #expect(throws: KeychainProblem.self) { try await secrets.save(entropy: entropy, deviceId: device) }
    #expect(items[legacy] == nil)
    #expect(items[sealed] == nil)
    #expect(items[material] == nil)
  }

  @Test("Face ID that can't be checked right now refuses the fill and keeps every copy")
  func faceIDUnavailable() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    await keys.set(answer: .unavailable)
    await #expect(throws: VaultKeyProblem.unavailable) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(items[sealed] != nil)
    #expect(items[material] != nil)
    await keys.set(answer: nil)
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
  }

  @Test("Removing the passcode loses the Face ID copy but sync keeps running from the material")
  func passcodeRemoved() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    items.delete(sealed)
    await keys.replaceKey()
    await keys.set(passcodeSet: false)
    await #expect(throws: VaultKeyProblem.keyLost) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
    #expect(await secrets.migrate(deviceId: device) == .nothing)
    #expect(items[legacy] == nil)
  }

  @Test("A phone restored from a backup has no copy of the phrase and asks to connect again")
  func restoredFromBackup() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    for item in [sealed, material, legacy] { items.delete(item) }
    await keys.replaceKey()
    #expect(throws: KeychainProblem.missing) { try secrets.startSecret(deviceId: device) }
    await #expect(throws: VaultKeyProblem.keyLost) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(await secrets.migrate(deviceId: device) == .nothing)
  }

  @Test("A phrase sealed to an invalidated or replaced key reads as lost, and nothing is deleted")
  func wrongKey() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    await keys.replaceKey()
    await #expect(throws: VaultKeyProblem.keyLost) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(items[sealed] != nil)
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
  }

  @Test("Cancelling Face ID changes nothing, even before the phrase has moved")
  func cancelled() async throws {
    try items.write(entropy, to: legacy)
    await keys.set(answer: .cancelled)
    await #expect(throws: VaultKeyProblem.cancelled) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(items[legacy] == entropy)
    #expect(items[sealed] == nil)
  }

  @Test("The first fill on an unmigrated phone asks, then fills from the readable phrase")
  func firstFillBeforeMigration() async throws {
    try items.write(entropy, to: legacy)
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
    await keys.set(answer: .cancelled)
    await #expect(throws: VaultKeyProblem.cancelled) { try await secrets.entropy(deviceId: device, reason: "Fill") }
  }

  @Test("An Expo-migrated phone ends with no readable phrase anywhere")
  func expoPhraseMoves() async throws {
    let expo = KeychainItem.expoSyncEntropy(deviceId: device)
    try items.write(entropy, to: expo)
    #expect(try secrets.startSecret(deviceId: device) == entropy)
    #expect(await secrets.migrate(deviceId: device) == .moved)
    #expect(items[expo] == nil)
    #expect(items[legacy] == nil)
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
  }

  @Test("An interrupted move of the Expo phrase keeps it for the next launch")
  func expoPhraseInterrupted() async throws {
    let expo = KeychainItem.expoSyncEntropy(deviceId: device)
    try items.write(entropy, to: expo)
    items.state.withLock { $0.failing = [material] }
    #expect(await secrets.migrate(deviceId: device) == .unsaved(.failed(errSecIO)))
    #expect(items[expo] == entropy)
    items.state.withLock { $0.failing = [] }
    #expect(await secrets.migrate(deviceId: device) == .moved)
    #expect(items[expo] == nil)
  }

  @Test("Migration deletes a matching legacy Expo phrase kept under an older device ID without touching unrelated accounts")
  func legacyExpoUnderPreviousDeviceIdRemovedOnMigrate() async throws {
    let previousExpo = KeychainItem.expoSyncEntropy(deviceId: "phoneoldexpo00000000000000")
    let unrelatedExpo = KeychainItem.expoSyncEntropy(deviceId: "phoneother0000000000000000")
    let otherEntropy = Data((32..<64).map { UInt8($0) })
    try items.write(entropy, to: legacy)
    try items.write(entropy, to: previousExpo)
    try items.write(otherEntropy, to: unrelatedExpo)

    #expect(await secrets.migrate(deviceId: device) == .moved)
    #expect(items[legacy] == nil)
    #expect(items[previousExpo] == nil)
    #expect(items[unrelatedExpo] == otherEntropy)
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
    #expect(try await secrets.entropy(deviceId: device, reason: "Fill") == entropy)
  }

  @Test("Saving a new pairing and running migration after sealing both delete a lingering matching Expo phrase")
  func lingeringExpoCleanedOnSaveAndAlreadyMigratedLaunch() async throws {
    let previousExpo = KeychainItem.expoSyncEntropy(deviceId: "phoneoldexpo00000000000000")
    let unrelatedExpo = KeychainItem.expoSyncEntropy(deviceId: "phoneother0000000000000000")
    let otherEntropy = Data((32..<64).map { UInt8($0) })
    try items.write(entropy, to: previousExpo)
    try items.write(otherEntropy, to: unrelatedExpo)

    try await secrets.save(entropy: entropy, deviceId: device)
    #expect(items[previousExpo] == nil)
    #expect(items[unrelatedExpo] == otherEntropy)

    try items.write(entropy, to: previousExpo)
    #expect(await secrets.migrate(deviceId: device) == .nothing)
    #expect(items[previousExpo] == nil)
    #expect(items[unrelatedExpo] == otherEntropy)
  }

  @Test("When the Face ID key is gone, sync still starts and turning sync off removes every copy")
  func keyGone() async throws {
    try await secrets.save(entropy: entropy, deviceId: device)
    items.delete(sealed)
    await #expect(throws: VaultKeyProblem.keyLost) { try await secrets.entropy(deviceId: device, reason: "Fill") }
    #expect(try secrets.startSecret(deviceId: device) == (try derived(entropy)))
    secrets.remove(deviceId: device)
    #expect(throws: KeychainProblem.missing) { try secrets.startSecret(deviceId: device) }
  }

  @Test("The Face ID window closes after five minutes")
  func windowLength() {
    var window = PresenceWindow()
    let start = ContinuousClock.now
    #expect(!window.isOpen(at: start))
    window.begin(at: start)
    #expect(window.isOpen(at: start + .seconds(299)))
    #expect(!window.isOpen(at: start + .seconds(300)))
    window.end()
    #expect(!window.isOpen(at: start))
  }
}
