import ArdiaCoreKit
import ArdiaWeb
import Foundation
import LocalAuthentication
import Observation
import Security
import UIKit

nonisolated struct VaultState: Codable, Hashable, Sendable {
  var enabled: Bool
  var offerToSave: Bool

  private struct ExpoState: Decodable {
    var activation: String?
    var denied: Bool?
  }

  static func decode(_ data: Data) -> VaultState? {
    guard data.count <= 4096 else { return nil }
    if let state = try? JSONDecoder().decode(VaultState.self, from: data) { return state }
    guard let expo = try? JSONDecoder().decode(ExpoState.self, from: data) else { return nil }
    if expo.denied == true { return VaultState(enabled: false, offerToSave: true) }
    guard let activation = expo.activation, UUID(uuidString: activation) != nil else { return nil }
    return VaultState(enabled: true, offerToSave: true)
  }
}

@Observable
public final class LiveLoginVault: LoginVault {
  public private(set) var enabled = false
  public private(set) var offerToSave = true
  public private(set) var needsPasscode = false
  public private(set) var saveFailed = false

  @ObservationIgnored private let sync: SyncCoordinator
  @ObservationIgnored private let currentSpace: () -> String?
  @ObservationIgnored private let readState: () throws(KeychainProblem) -> Data
  @ObservationIgnored private let writeState: (Data) throws(KeychainProblem) -> Void
  @ObservationIgnored private(set) var stateKnown = false
  @ObservationIgnored private var unlockObserver: (any NSObjectProtocol)?
  @ObservationIgnored private var sealed: [String: (owner: String, origin: String, username: String, sealed: String)] = [:]

  public convenience init(sync: SyncCoordinator, currentSpace: @escaping () -> String?) {
    self.init(
      sync: sync, currentSpace: currentSpace,
      readState: { () throws(KeychainProblem) -> Data in
        try LiveLoginVault.readState(
          native: { () throws(KeychainProblem) -> Data in try KeychainItem.loginsState.read() },
          expo: { () throws(KeychainProblem) -> Data in try KeychainItem.expoLoginsState.read() })
      },
      writeState: { data throws(KeychainProblem) in try KeychainItem.loginsState.write(data) })
    unlockObserver = NotificationCenter.default.addObserver(
      forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated { _ = self?.loadState() }
    }
  }

  init(
    sync: SyncCoordinator, currentSpace: @escaping () -> String?, readState: @escaping () throws(KeychainProblem) -> Data,
    writeState: @escaping (Data) throws(KeychainProblem) -> Void
  ) {
    self.sync = sync
    self.currentSpace = currentSpace
    self.readState = readState
    self.writeState = writeState
    loadState()
  }

  nonisolated static func readState(
    native: () throws(KeychainProblem) -> Data, expo: () throws(KeychainProblem) -> Data
  ) throws(KeychainProblem) -> Data {
    do {
      return try native()
    } catch .missing {
      return try expo()
    }
  }

  @discardableResult
  func loadState() -> Bool {
    guard !stateKnown else { return true }
    let state: VaultState
    do {
      state = VaultState.decode(try readState()) ?? VaultState(enabled: false, offerToSave: true)
    } catch .missing {
      state = VaultState(enabled: false, offerToSave: true)
    } catch {
      return false
    }
    enabled = state.enabled
    offerToSave = state.offerToSave
    stateKnown = true
    return true
  }

  public var count: Int {
    sync.view?.logins.reduce(0) { $0 + $1.logins.count } ?? 0
  }

  public var offersToSave: Bool { enabled && offerToSave && sync.session != nil }

  private func profile() -> ViewProfile? {
    sync.view.flatMap { Self.profile(in: $0, space: currentSpace()) }
  }

  nonisolated static func profile(in view: SyncView, space: String?) -> ViewProfile? {
    view.profiles.first { $0.syncId == space } ?? view.profiles.first(where: \.isDefault) ?? view.profiles.first
  }

  nonisolated static func logins(in view: SyncView, space: String?, origin: String) -> [(owner: String, login: ViewLogin)] {
    guard let owner = profile(in: view, space: space)?.loginsOwner else { return [] }
    return view.logins.filter { $0.owner == owner }.flatMap { group in
      group.logins.filter { $0.origin == origin }.map { (group.owner, $0) }
    }
  }

  public func logins(for origin: LoginOrigin) async -> [SavedLogin] {
    loadState()
    guard enabled, let view = sync.view else { return [] }
    var found: [SavedLogin] = []
    for (owner, login) in Self.logins(in: view, space: currentSpace(), origin: origin.value) {
      let id = UUID().uuidString.lowercased()
      sealed[id] = (owner, login.origin, login.username, login.sealed)
      found.append(SavedLogin(id: id, username: login.username, profile: owner))
    }
    if sealed.count > 512 { sealed = sealed.filter { entry in found.contains { $0.id == entry.key } } }
    return Array(found.prefix(LoginOffer.menuRows * 4))
  }

  public func decide(origin: LoginOrigin, username: String, password: String) async -> SaveDecision {
    loadState()
    guard offersToSave else { return .none }
    let owner = profile()?.loginsOwner
    let existing =
      sync.view?.logins.contains { $0.owner == owner && $0.logins.contains { $0.origin == origin.value && $0.username == username } } ?? false
    return existing ? .update : .save
  }

  public func save(origin: LoginOrigin, username: String, password: String) async -> Bool {
    guard offersToSave, let session = sync.session, let profile = profile() else { return false }
    do {
      let sealed = try await session.session.sealPassword(password: password, origin: origin.value, username: username)
      try await session.session.saveLogin(owner: profile.loginsOwner, origin: origin.value, username: username, sealed: sealed, profileSyncId: profile.syncId)
      saveFailed = false
      Task { await sync.cycleNow() }
      return true
    } catch {
      saveFailed = true
      return false
    }
  }

  public func password(for login: SavedLogin, origin: LoginOrigin) async -> String? {
    guard enabled, let entry = sealed[login.id], entry.origin == origin.value, let session = sync.session else { return nil }
    guard await authenticate() else { return nil }
    return try? await session.session.openPassword(sealed: entry.sealed, origin: entry.origin, username: entry.username)
  }

  private func authenticate() async -> Bool {
    let context = LAContext()
    context.localizedFallbackTitle = ""
    do {
      guard try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: String(localized: "Fill your saved password")) else { return false }
      _ = try KeychainItem.loginsKey.read(context: context)
      return true
    } catch KeychainProblem.missing {
      return (try? KeychainItem.loginsKey.write(Self.randomKey())) != nil
    } catch {
      return false
    }
  }

  static func randomKey() -> Data {
    var bytes = [UInt8](repeating: 0, count: 32)
    _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
    return Data(bytes)
  }

  public func setEnabled(_ on: Bool) -> Bool {
    guard loadState() else { return false }
    if on {
      do {
        try KeychainItem.loginsKey.write(Self.randomKey())
        needsPasscode = false
      } catch {
        needsPasscode = true
        return false
      }
    }
    enabled = on
    return persist()
  }

  public func setOfferToSave(_ on: Bool) -> Bool {
    guard loadState() else { return false }
    offerToSave = on
    return persist()
  }

  public func removeFromPhone() -> Bool {
    sealed.removeAll()
    enabled = false
    stateKnown = true
    KeychainItem.loginsKey.delete()
    return persist()
  }

  private func persist() -> Bool {
    guard stateKnown, let data = try? JSONEncoder().encode(VaultState(enabled: enabled, offerToSave: offerToSave)) else { return false }
    do {
      try writeState(data)
      return true
    } catch {
      return false
    }
  }
}
