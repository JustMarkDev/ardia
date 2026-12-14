import Foundation
import Security
import Testing
@testable import ArdiaRuntime

final class FakeKeychain: KeychainOperations {
  var stored: Data?
  var addStatus: OSStatus = errSecSuccess
  var updateStatus: OSStatus?
  private(set) var calls: [String] = []
  private(set) var deletedAccounts: [String] = []
  private(set) var accessible: String?

  init(stored: Data? = nil) {
    self.stored = stored
  }

  func update(_ query: [String: Any], _ changes: [String: Any]) -> OSStatus {
    calls.append("update")
    if let updateStatus { return updateStatus }
    guard stored != nil else { return errSecItemNotFound }
    #expect(changes[kSecAttrService as String] == nil)
    #expect(changes[kSecAttrAccount as String] == nil)
    stored = changes[kSecValueData as String] as? Data
    accessible = changes[kSecAttrAccessible as String] as? String
    return errSecSuccess
  }

  func add(_ attributes: [String: Any]) -> OSStatus {
    calls.append("add")
    if stored != nil { return errSecDuplicateItem }
    guard addStatus == errSecSuccess else { return addStatus }
    stored = attributes[kSecValueData as String] as? Data
    accessible = attributes[kSecAttrAccessible as String] as? String
    return errSecSuccess
  }

  func delete(_ query: [String: Any]) -> OSStatus {
    calls.append("delete")
    if let account = query[kSecAttrAccount as String] as? String {
      deletedAccounts.append(account)
    }
    stored = nil
    return errSecSuccess
  }
}

@Suite("Keychain writes")
struct KeychainItemTests {
  let item = KeychainItem.syncEntropy(deviceId: "device")

  @Test("An existing secret is replaced in place and never deleted first")
  func updatesInPlace() throws {
    let keychain = FakeKeychain(stored: Data([1]))
    try item.write(Data([2]), using: keychain)
    #expect(keychain.calls == ["update"])
    #expect(keychain.stored == Data([2]))
    #expect(keychain.accessible == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
  }

  @Test("A failed write keeps the old secret")
  func failedWriteKeepsSecret() {
    let keychain = FakeKeychain(stored: Data([1]))
    keychain.updateStatus = errSecInteractionNotAllowed
    #expect(throws: KeychainProblem.unavailable) { try item.write(Data([2]), using: keychain) }
    #expect(keychain.stored == Data([1]))
    #expect(!keychain.calls.contains("delete"))
  }

  @Test("A missing item is added")
  func addsWhenMissing() throws {
    let keychain = FakeKeychain()
    try item.write(Data([3]), using: keychain)
    #expect(keychain.calls == ["update", "add"])
    #expect(keychain.stored == Data([3]))
  }

  @Test("An item that appears between update and add is updated again")
  func raceRetries() throws {
    final class Racing: KeychainOperations {
      let inner = FakeKeychain()
      var raced = false
      func update(_ query: [String: Any], _ changes: [String: Any]) -> OSStatus { inner.update(query, changes) }
      func add(_ attributes: [String: Any]) -> OSStatus {
        if !raced {
          raced = true
          inner.stored = Data([9])
        }
        return inner.add(attributes)
      }
      func delete(_ query: [String: Any]) -> OSStatus { inner.delete(query) }
    }
    let keychain = Racing()
    try item.write(Data([4]), using: keychain)
    #expect(keychain.inner.stored == Data([4]))
  }

  @Test("A presence-protected key that already exists is kept without a prompt")
  func presenceKeyIsKept() throws {
    let keychain = FakeKeychain(stored: Data([5]))
    try KeychainItem.loginsKey.write(Data([6]), using: keychain)
    #expect(keychain.calls == ["add"])
    #expect(keychain.stored == Data([5]))
  }

  @Test("Sync entropy uses a native account and falls back to Expo's key on read")
  func syncEntropyReadsNativeThenExpo() throws {
    #expect(KeychainItem.syncEntropy(deviceId: "dev1").account == "native:dev1")
    #expect(KeychainItem.expoSyncEntropy(deviceId: "dev1").account == "dev1")
    let fromNative = try KeychainItem.readSyncEntropy(
      native: { Data([1]) },
      expo: { Data([2]) })
    #expect(fromNative == Data([1]))
    let fromExpo = try KeychainItem.readSyncEntropy(
      native: { () throws(KeychainProblem) -> Data in throw .missing },
      expo: { Data([2]) })
    #expect(fromExpo == Data([2]))
    #expect(throws: KeychainProblem.unavailable) {
      try KeychainItem.readSyncEntropy(
        native: { () throws(KeychainProblem) -> Data in throw .unavailable },
        expo: { Data([2]) })
    }
  }

  @Test("Deleting sync entropy preserves Expo's shared key when requested")
  func deleteSyncEntropyPreservesExpo() {
    let keepingExpo = FakeKeychain()
    KeychainItem.deleteSyncEntropy(deviceId: "dev1", preservingExpo: true, using: keepingExpo)
    #expect(keepingExpo.deletedAccounts == ["native:dev1"])
    let cleaningBoth = FakeKeychain()
    KeychainItem.deleteSyncEntropy(deviceId: "dev1", preservingExpo: false, using: cleaningBoth)
    #expect(cleaningBoth.deletedAccounts == ["native:dev1", "dev1"])
  }
}
