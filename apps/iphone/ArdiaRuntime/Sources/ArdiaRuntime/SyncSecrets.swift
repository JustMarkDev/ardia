import ArdiaCoreKit
import Foundation

nonisolated protocol SecretItems: Sendable {
  func read(_ item: KeychainItem) throws(KeychainProblem) -> Data
  func write(_ data: Data, to item: KeychainItem) throws(KeychainProblem)
  func delete(_ item: KeychainItem)
  func accounts(in service: String) throws(KeychainProblem) -> [String]
}

nonisolated struct KeychainSecretItems: SecretItems {
  func read(_ item: KeychainItem) throws(KeychainProblem) -> Data { try item.read() }
  func write(_ data: Data, to item: KeychainItem) throws(KeychainProblem) { try item.write(data) }
  func delete(_ item: KeychainItem) { item.delete() }
  func accounts(in service: String) throws(KeychainProblem) -> [String] { try KeychainItem.accounts(in: service) }
}

nonisolated public struct SyncSecrets: Sendable {
  public enum Migration: Hashable, Sendable {
    case nothing
    case moved
    case kept(VaultKeyProblem)
    case unsaved(KeychainProblem)
  }

  let items: any SecretItems
  let keys: any PresenceKeys
  let materialOf: @Sendable (Data) throws -> Data

  public static let live = SyncSecrets(
    items: KeychainSecretItems(), keys: EnclavePresenceKeys.shared, materialOf: { try syncMaterialOf(entropy: $0) })

  public func startSecret(deviceId: String) throws(KeychainProblem) -> Data {
    do {
      return try items.read(.syncMaterial(deviceId: deviceId))
    } catch .missing {
      return try readableEntropy(deviceId: deviceId)
    }
  }

  private func readableEntropy(deviceId: String) throws(KeychainProblem) -> Data {
    do {
      return try items.read(.syncEntropy(deviceId: deviceId))
    } catch .missing {
      return try items.read(.expoSyncEntropy(deviceId: deviceId))
    }
  }

  @concurrent
  public func save(entropy: Data, deviceId: String) async throws(KeychainProblem) {
    do throws(SealFailure) {
      try await seal(entropy, deviceId: deviceId)
    } catch {
      switch error {
      case .kept(.passcodeRequired):
        try items.write(entropy, to: .syncEntropy(deviceId: deviceId))
        return
      case .kept(.unavailable): throw .unavailable
      case .kept: throw .failed(errSecInternalComponent)
      case .unsaved(let problem): throw problem
      }
    }
    try? deleteMatchingExpo { $0 == entropy }
  }

  enum SealFailure: Error {
    case kept(VaultKeyProblem)
    case unsaved(KeychainProblem)
  }

  @concurrent
  public func migrate(deviceId: String) async -> Migration {
    let entropy: Data
    do {
      entropy = try readableEntropy(deviceId: deviceId)
    } catch .missing {
      pruneMatchingExpo(deviceId: deviceId)
      return .nothing
    } catch {
      return .unsaved(error)
    }
    do throws(SealFailure) {
      try await seal(entropy, deviceId: deviceId)
    } catch {
      switch error {
      case .kept(let problem): return .kept(problem)
      case .unsaved(let problem): return .unsaved(problem)
      }
    }
    do {
      try deleteMatchingExpo(excluding: deviceId) { $0 == entropy }
    } catch {
      return .unsaved(error)
    }
    deleteReadable(deviceId: deviceId)
    return .moved
  }

  @concurrent
  public func entropy(deviceId: String, reason: String) async throws(VaultKeyProblem) -> Data {
    let sealed: Data
    do {
      sealed = try items.read(.sealedSyncEntropy(deviceId: deviceId))
    } catch .missing {
      return try await legacyEntropy(deviceId: deviceId, reason: reason)
    } catch .unavailable {
      throw .unavailable
    } catch {
      throw .failed
    }
    return try await keys.open(sealed, reason: reason)
  }

  @concurrent
  public func prepare() async throws(VaultKeyProblem) {
    try await keys.prepare()
  }

  public func lock() async {
    await keys.lock()
  }

  public func remove(deviceId: String) {
    items.delete(.sealedSyncEntropy(deviceId: deviceId))
    items.delete(.syncMaterial(deviceId: deviceId))
    deleteReadable(deviceId: deviceId)
  }

  private func deleteReadable(deviceId: String) {
    items.delete(.syncEntropy(deviceId: deviceId))
    items.delete(.expoSyncEntropy(deviceId: deviceId))
  }

  private func pruneMatchingExpo(deviceId: String) {
    guard (try? items.read(.sealedSyncEntropy(deviceId: deviceId))) != nil,
      let material = try? items.read(.syncMaterial(deviceId: deviceId))
    else { return }
    try? deleteMatchingExpo { candidate in
      (try? materialOf(candidate)) == material
    }
  }

  private func deleteMatchingExpo(excluding excluded: String? = nil, matching predicate: (Data) -> Bool) throws(KeychainProblem) {
    let accounts = try items.accounts(in: KeychainItem.syncService)
    var toDelete: [KeychainItem] = []
    for account in accounts where account != excluded && KeychainItem.isExpoSyncAccount(account) {
      let item = KeychainItem.expoSyncEntropy(deviceId: account)
      let candidate: Data
      do {
        candidate = try items.read(item)
      } catch .missing {
        continue
      } catch .unavailable {
        throw .unavailable
      } catch {
        continue
      }
      if predicate(candidate) {
        toDelete.append(item)
      }
    }
    for item in toDelete {
      items.delete(item)
    }
  }

  private func legacyEntropy(deviceId: String, reason: String) async throws(VaultKeyProblem) -> Data {
    let entropy: Data
    do {
      entropy = try readableEntropy(deviceId: deviceId)
    } catch .missing {
      throw .keyLost
    } catch .unavailable {
      throw .unavailable
    } catch {
      throw .failed
    }
    try await keys.authenticate(reason: reason)
    return entropy
  }

  private func seal(_ entropy: Data, deviceId: String) async throws(SealFailure) {
    let sealed: Data
    let material: Data
    do {
      sealed = try await keys.seal(entropy)
    } catch {
      throw .kept(error)
    }
    do {
      material = try materialOf(entropy)
    } catch {
      throw .kept(.failed)
    }
    do throws(KeychainProblem) {
      try items.write(sealed, to: .sealedSyncEntropy(deviceId: deviceId))
      try items.write(material, to: .syncMaterial(deviceId: deviceId))
      guard try items.read(.sealedSyncEntropy(deviceId: deviceId)) == sealed,
        try items.read(.syncMaterial(deviceId: deviceId)) == material
      else { throw KeychainProblem.failed(errSecDecode) }
    } catch {
      throw .unsaved(error)
    }
  }
}
