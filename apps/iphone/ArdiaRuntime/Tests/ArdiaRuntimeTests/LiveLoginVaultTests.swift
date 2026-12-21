import ArdiaCoreKit
import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Saved passwords state")
struct LiveLoginVaultTests {
  final class FakeState {
    var stored: Data?
    var locked = false
    var writes: [Data] = []

    func read() throws(KeychainProblem) -> Data {
      if locked { throw .unavailable }
      guard let stored else { throw .missing }
      return stored
    }

    func write(_ data: Data) throws(KeychainProblem) {
      if locked { throw .unavailable }
      stored = data
      writes.append(data)
    }
  }

  static let expoState = """
    {"activation":"6F1C2B9E-3D4A-4C5B-9E8F-1A2B3C4D5E6F","connection":"c-01","serial":3,"content":"r-content","digest":"r-digest",\
    "indexKey":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="}
    """

  func vault(_ state: FakeState) -> LiveLoginVault {
    let unused = FileManager.default.temporaryDirectory.appending(path: "vault-\(UUID().uuidString)", directoryHint: .isDirectory)
    let sync = SyncCoordinator(runtime: CoreRuntime(), paths: CorePaths.scratch(in: unused), deviceName: "iPhone")
    return LiveLoginVault(
      sync: sync, currentSpace: { nil },
      readState: { () throws(KeychainProblem) -> Data in try state.read() },
      writeState: { data throws(KeychainProblem) in try state.write(data) })
  }

  @Test("A locked launch never turns saved passwords off")
  func lockedLaunchKeepsSetting() throws {
    let state = FakeState()
    state.stored = try JSONEncoder().encode(VaultState(enabled: true, offerToSave: false))
    state.locked = true
    let vault = vault(state)
    #expect(!vault.stateKnown)
    #expect(!vault.setOfferToSave(true))
    #expect(state.writes.isEmpty)
    state.locked = false
    #expect(vault.loadState())
    #expect(vault.enabled)
    #expect(!vault.offerToSave)
    #expect(vault.setOfferToSave(true))
    #expect(try JSONDecoder().decode(VaultState.self, from: try #require(state.stored)) == VaultState(enabled: true, offerToSave: true))
  }

  @Test("The Expo app's Keychain state keeps saved passwords on")
  func expoStateDecodes() {
    let state = FakeState()
    state.stored = Data(Self.expoState.utf8)
    let vault = vault(state)
    #expect(vault.stateKnown)
    #expect(vault.enabled)
    #expect(vault.offerToSave)
    #expect(state.writes.isEmpty)
  }

  @Test("A denied or missing Expo state reads as off", arguments: [Optional("{\"denied\":true}"), nil])
  func offStates(stored: String?) {
    let state = FakeState()
    state.stored = stored.map { Data($0.utf8) }
    let vault = vault(state)
    #expect(vault.stateKnown)
    #expect(!vault.enabled)
  }

  @Test("The Expo app's state is read only when the native state has never been written")
  func expoStateIsAFallback() throws {
    let native = FakeState()
    let expo = FakeState()
    expo.stored = Data(Self.expoState.utf8)
    let read = { () throws(KeychainProblem) -> Data in
      try LiveLoginVault.readState(
        native: { () throws(KeychainProblem) -> Data in try native.read() }, expo: { () throws(KeychainProblem) -> Data in try expo.read() })
    }
    #expect(try read() == Data(Self.expoState.utf8))
    native.stored = try JSONEncoder().encode(VaultState(enabled: false, offerToSave: true))
    #expect(try read() == native.stored)
    native.stored = nil
    native.locked = true
    #expect(throws: KeychainProblem.unavailable) { try read() }
    #expect(expo.writes.isEmpty)
  }

  @Test("Turning passwords off or removing them writes only the native state and never the Expo app's items")
  func writesStayNative() throws {
    let state = FakeState()
    state.stored = Data(Self.expoState.utf8)
    let vault = vault(state)
    #expect(vault.enabled)
    #expect(vault.setOfferToSave(false))
    #expect(vault.removeFromPhone())
    #expect(try JSONDecoder().decode(VaultState.self, from: try #require(state.stored)) == VaultState(enabled: false, offerToSave: false))
    #expect(state.writes.count == 2)
  }

  @Test("The native app's Keychain items never share an account with the Expo app's")
  func itemsAreSeparate() {
    for item in [KeychainItem.loginsState, .loginsKey, .presencePublicKey, .presenceEnclaveKey, .presenceSoftwareKey] {
      #expect(item.service == KeychainItem.loginsService)
      #expect(!KeychainItem.expoAccounts.contains(item.account))
    }
    #expect(KeychainItem.expoLoginsState.account == "state")
  }

  @Test("Suggestions come only from the current Space's logins")
  func suggestionsFollowTheSpace() {
    func profile(_ id: String, owner: String, isDefault: Bool) -> ViewProfile {
      ViewProfile(
        syncId: id, name: id, color: nil, icon: nil, isDefault: isDefault, theme: nil, sendTargets: [], deviceTabs: [],
        pinned: ViewPinned(tiles: [], sections: []), bookmarks: [], history: [], loginsOwner: owner)
    }
    let origin = "https://example.com"
    let view = SyncView(
      devices: [],
      profiles: [profile("work", owner: "owner-work", isDefault: false), profile("home", owner: "owner-home", isDefault: true)],
      logins: [
        ViewLoginOwner(owner: "owner-work", logins: [ViewLogin(origin: origin, username: "w@example.com", sealed: "s1")]),
        ViewLoginOwner(owner: "owner-home", logins: [ViewLogin(origin: origin, username: "h@example.com", sealed: "s2")]),
      ],
      loginsTruncated: false, search: nil, look: nil)
    #expect(LiveLoginVault.logins(in: view, space: "work", origin: origin).map(\.login.username) == ["w@example.com"])
    #expect(LiveLoginVault.logins(in: view, space: nil, origin: origin).map(\.login.username) == ["h@example.com"])
    #expect(LiveLoginVault.logins(in: view, space: "work", origin: "https://other.example").isEmpty)
  }
}
