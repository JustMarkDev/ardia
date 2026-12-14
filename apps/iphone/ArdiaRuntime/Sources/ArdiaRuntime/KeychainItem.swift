import ArdiaDesign
import Foundation
import LocalAuthentication
import Security

nonisolated public enum KeychainProblem: Error, Hashable, Sendable {
  case missing
  case denied
  case unavailable
  case failed(OSStatus)
}

nonisolated public struct KeychainItem: Hashable, Sendable {
  public enum Access: Hashable, Sendable {
    case afterFirstUnlock
    case passcodeSet
    case passcodeSetWithPresence
  }

  public static let syncService = "Ardia Sync Key"
  public static let loginsService = AppIdentity.current.identifier("in-app-logins")

  public let service: String
  public let account: String
  public let access: Access

  public init(service: String, account: String, access: Access) {
    self.service = service
    self.account = account
    self.access = access
  }

  public static func syncEntropy(deviceId: String) -> KeychainItem {
    KeychainItem(service: syncService, account: "native:\(deviceId)", access: .afterFirstUnlock)
  }

  public static func expoSyncEntropy(deviceId: String) -> KeychainItem {
    KeychainItem(service: syncService, account: deviceId, access: .afterFirstUnlock)
  }

  public static func readSyncEntropy(deviceId: String) throws(KeychainProblem) -> Data {
    try readSyncEntropy(
      native: { () throws(KeychainProblem) -> Data in try syncEntropy(deviceId: deviceId).read() },
      expo: { () throws(KeychainProblem) -> Data in try expoSyncEntropy(deviceId: deviceId).read() })
  }

  static func readSyncEntropy(
    native: () throws(KeychainProblem) -> Data, expo: () throws(KeychainProblem) -> Data
  ) throws(KeychainProblem) -> Data {
    do {
      return try native()
    } catch .missing {
      return try expo()
    }
  }

  public static func deleteSyncEntropy(deviceId: String, preservingExpo: Bool) {
    deleteSyncEntropy(deviceId: deviceId, preservingExpo: preservingExpo, using: SystemKeychain())
  }

  static func deleteSyncEntropy(deviceId: String, preservingExpo: Bool, using keychain: some KeychainOperations) {
    syncEntropy(deviceId: deviceId).delete(using: keychain)
    if !preservingExpo {
      expoSyncEntropy(deviceId: deviceId).delete(using: keychain)
    }
  }

  public static let loginsState = KeychainItem(service: loginsService, account: "native-state", access: .passcodeSet)
  public static let loginsKey = KeychainItem(service: loginsService, account: "native-key", access: .passcodeSetWithPresence)
  public static let expoLoginsState = KeychainItem(service: loginsService, account: "state", access: .passcodeSet)
  public static let expoAccounts: Set<String> = ["state", "key", "key-tag"]

  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecUseDataProtectionKeychain as String: true,
      kSecAttrSynchronizable as String: false,
    ]
  }

  public func read(context: LAContext? = nil) throws(KeychainProblem) -> Data {
    var query = query
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    if let context { query[kSecUseAuthenticationContext as String] = context }
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    switch status {
    case errSecSuccess:
      guard let data = result as? Data else { throw .failed(status) }
      return data
    case errSecItemNotFound: throw .missing
    case errSecUserCanceled, errSecAuthFailed: throw .denied
    case errSecInteractionNotAllowed: throw .unavailable
    default: throw .failed(status)
    }
  }

  public func write(_ data: Data) throws(KeychainProblem) {
    try write(data, using: SystemKeychain())
  }

  func write(_ data: Data, using keychain: some KeychainOperations) throws(KeychainProblem) {
    var attributes = query
    attributes[kSecValueData as String] = data
    attributes[kSecAttrLabel as String] = service
    switch access {
    case .afterFirstUnlock:
      attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    case .passcodeSet:
      attributes[kSecAttrAccessible as String] = kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly
    case .passcodeSetWithPresence:
      guard
        let control = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .userPresence, nil)
      else { throw .unavailable }
      attributes[kSecAttrAccessControl as String] = control
      let status = keychain.add(attributes)
      if status == errSecDuplicateItem { return }
      try Self.check(status)
      return
    }
    var changes = attributes
    for key in query.keys { changes[key] = nil }
    for _ in 0..<2 {
      let updated = keychain.update(query, changes)
      guard updated == errSecItemNotFound else { return try Self.check(updated) }
      let added = keychain.add(attributes)
      guard added == errSecDuplicateItem else { return try Self.check(added) }
    }
    throw .failed(errSecDuplicateItem)
  }

  private static func check(_ status: OSStatus) throws(KeychainProblem) {
    switch status {
    case errSecSuccess: return
    case errSecInteractionNotAllowed, errSecNotAvailable: throw .unavailable
    default: throw .failed(status)
    }
  }

  @discardableResult
  public func delete() -> Bool {
    delete(using: SystemKeychain())
  }

  @discardableResult
  func delete(using keychain: some KeychainOperations) -> Bool {
    let status = keychain.delete(query)
    return status == errSecSuccess || status == errSecItemNotFound
  }
}

nonisolated protocol KeychainOperations {
  func update(_ query: [String: Any], _ changes: [String: Any]) -> OSStatus
  func add(_ attributes: [String: Any]) -> OSStatus
  func delete(_ query: [String: Any]) -> OSStatus
}

nonisolated struct SystemKeychain: KeychainOperations {
  func update(_ query: [String: Any], _ changes: [String: Any]) -> OSStatus {
    SecItemUpdate(query as CFDictionary, changes as CFDictionary)
  }

  func add(_ attributes: [String: Any]) -> OSStatus {
    SecItemAdd(attributes as CFDictionary, nil)
  }

  func delete(_ query: [String: Any]) -> OSStatus {
    SecItemDelete(query as CFDictionary)
  }
}
