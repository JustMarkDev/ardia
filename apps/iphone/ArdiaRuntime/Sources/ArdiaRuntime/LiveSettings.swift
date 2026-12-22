import ArdiaCoreKit
import ArdiaDesign
import ArdiaSettings
import ArdiaShell
import Foundation
import Observation
import UIKit
import WebKit

public struct SettingsHooks {
  public var refreshBlocking: () -> Void
  public var openPage: (String) -> Void
  public var neverSavedCount: () -> Int
  public var clearNeverSaved: () -> Void
  public var exportTabs: () -> Void
  public var nightShadeChanged: () -> Void
  public var setNotifications: (NotificationKind, Bool) -> Void

  public init(
    refreshBlocking: @escaping () -> Void = {}, openPage: @escaping (String) -> Void = { _ in }, neverSavedCount: @escaping () -> Int = { 0 },
    clearNeverSaved: @escaping () -> Void = {}, exportTabs: @escaping () -> Void = {}, nightShadeChanged: @escaping () -> Void = {},
    setNotifications: @escaping (NotificationKind, Bool) -> Void = { _, _ in }
  ) {
    self.refreshBlocking = refreshBlocking
    self.openPage = openPage
    self.neverSavedCount = neverSavedCount
    self.clearNeverSaved = clearNeverSaved
    self.exportTabs = exportTabs
    self.nightShadeChanged = nightShadeChanged
    self.setNotifications = setNotifications
  }
}

@Observable
public final class LiveSettings: SettingsServices {
  public private(set) var values: [SettingsKey: SettingsValue] = [:]
  public private(set) var isBusy: Set<SettingsBusy> = []
  public private(set) var scanner = ScannerState.scanning
  public private(set) var lastError: String?
  public private(set) var listRefusal: String?
  public var offers: SettingsOffers
  public var notifications = NotificationsState()
  public let themes: (any ThemeMaker)? = LiveThemeMaker()
  @ObservationIgnored public var macTheme: (Bool) -> SavedTheme? = { _ in nil }

  @ObservationIgnored private let runtime: CoreRuntime
  @ObservationIgnored private let coordinator: SyncCoordinator
  @ObservationIgnored private let vault: LiveLoginVault
  @ObservationIgnored private let bundledLists: [String]
  @ObservationIgnored let customLists: CustomFilterLists
  @ObservationIgnored let sites: SiteStore
  @ObservationIgnored var ruleCount: (String) -> Int? = { _ in nil }
  @ObservationIgnored public var hooks = SettingsHooks()
  @ObservationIgnored private var keys: [SettingsKey: SettingKey] = [:]
  @ObservationIgnored private var events: Task<Void, Never>?

  public init(
    runtime: CoreRuntime, sync: SyncCoordinator, vault: LiveLoginVault, bundledLists: [String], offers: SettingsOffers,
    customLists: CustomFilterLists = .standard(), sites: SiteStore = SiteStore()
  ) {
    self.runtime = runtime
    coordinator = sync
    self.vault = vault
    self.bundledLists = bundledLists
    self.offers = offers
    self.customLists = customLists
    self.sites = sites
  }

  public func start() async {
    guard await runtime.openedClient() != nil else { return }
    reload()
    await customLists.load()
    hooks.refreshBlocking()
    let stream = runtime.mobileEvents()
    events?.cancel()
    events = Task { [weak self] in
      for await event in stream {
        guard let self else { return }
        if case .settingsChanged = event { self.reload() }
        if case .resync = event { self.reload() }
      }
    }
  }

  public func reload() {
    guard let settings = runtime.client?.settings else { return }
    if keys.isEmpty { keys = SettingsBridge.coreKeys(settings) }
    var next: [SettingsKey: SettingsValue] = [:]
    for (key, core) in keys { next[key] = SettingsBridge.appValue(settings.get(key: core), for: key) }
    if next != values { values = next }
    UserDefaults.standard.set(bool(.pageSummaries), forKey: SettingsKey.pageSummaries.rawValue)
  }

  public func value(_ key: SettingsKey) -> SettingsValue {
    values[key] ?? .unset
  }

  public func set(_ key: SettingsKey, to value: SettingsValue) {
    guard let client = runtime.client, let core = keys[key], let converted = SettingsBridge.coreValue(value, for: key) else { return }
    do {
      try client.settings.set(key: core, value: converted)
      values[key] = SettingsBridge.appValue(client.settings.get(key: core), for: key)
      lastError = nil
    } catch {
      lastError = UserMessage.text(for: CoreMapping.error(folding: error))
      return
    }
    switch key {
    case .searchEngine, .searchSuggestions: runtime.configureOmnibox(client, customEngines: runtime.syncView?.search?.customEngines ?? [])
    case .blockingAds, .blockingTrackers, .blockingCookieBanners: hooks.refreshBlocking()
    case .nightShade: hooks.nightShadeChanged()
    case .pageSummaries: UserDefaults.standard.set(bool(.pageSummaries), forKey: SettingsKey.pageSummaries.rawValue)
    default: break
    }
  }

  private func raw(_ key: SettingKey) -> SettingValue {
    runtime.client?.settings.get(key: key) ?? .unset
  }

  private func setRaw(_ key: SettingKey, _ value: SettingValue) -> Bool {
    guard let client = runtime.client else { return false }
    return (try? client.settings.set(key: key, value: value)) != nil
  }

  public var sync: SyncSummary {
    let devices = (coordinator.view?.devices ?? []).filter { !$0.isCurrent }.map { device in
      SyncDeviceRow(
        id: device.id, name: device.name, kind: Self.kind(device),
        lastSeen: device.lastSeen.map { Date(unixMilliseconds: $0).formatted(.relative(presentation: .numeric, unitsStyle: .narrow)) })
    }
    return SyncSummary(
      isEnabled: coordinator.isEnabled,
      attention: Self.attention(coordinator.health),
      statusText: coordinator.isHeldByLegacyInbox && coordinator.isEnabled
        ? String(localized: "Sync paused. Ardia will retry pending history changes from before the update.")
        : Self.status(coordinator.health, pending: coordinator.pending),
      hasOversized: false,
      deviceName: coordinator.deviceName,
      folderName: coordinator.pairing?.folderName,
      devices: devices,
      passwordsLeftOnPhone: false
    )
  }

  nonisolated static func kind(_ device: ViewDevice) -> SyncDeviceRow.Kind {
    switch device.kind {
    case .phone: .phone
    case .mac: ["iMac", "Mac Studio", "Mac mini", "Mac Pro"].contains { device.name.localizedCaseInsensitiveContains($0) } ? .desktop : .laptop
    }
  }

  nonisolated static func attention(_ health: SyncHealth) -> ArdiaSettings.SyncAttention {
    switch health {
    case .off, .ok, .connecting: .none
    case .offline: .stalled
    case .folderProblem, .chainMissing: .folder
    case .needsReset, .pairingLost: .reset
    }
  }

  nonisolated static func status(_ health: SyncHealth, pending: UInt64) -> String {
    switch health {
    case .off: ""
    case .connecting: String(localized: "Connecting…")
    case .ok(let at):
      if pending > 0 { String(localized: "Waiting to send \(pending) changes") }
      else if let at { String(localized: "Synced \(Date(unixMilliseconds: at).formatted(.relative(presentation: .named)))") }
      else { String(localized: "Synced") }
    case .offline: String(localized: "Waiting for iCloud Drive")
    case .folderProblem: String(localized: "Ardia can’t find the sync folder.")
    case .chainMissing: String(localized: "Your Mac hasn’t synced to this folder yet.")
    case .needsReset: String(localized: "Sync needs to be set up again.")
    case .pairingLost: String(localized: "Sync was turned off when Ardia updated. Connect again with the code from your Mac.")
    }
  }

  public var connect: ConnectProgress {
    ConnectProgress(phraseAdded: coordinator.phraseAdded, isConnecting: coordinator.isConnecting, folderProblem: coordinator.folderProblem)
  }

  public var passwords: PasswordsState {
    PasswordsState(
      supported: true, enabled: vault.enabled, count: vault.count, offerToSave: vault.offerToSave, neverSaved: hooks.neverSavedCount(),
      needsPasscode: vault.needsPasscode || vault.keyProblem == .passcodeRequired, lockUnavailable: vault.keyProblem == .unavailable,
      saveFailed: vault.saveFailed, leftOnPhone: false, needsPairing: vault.keyProblem == .keyLost)
  }

  private var selectedLists: [String] {
    SettingsBridge.ids(raw(.filterSelection)) ?? bundledLists
  }

  public var filterLists: [FilterListRow] {
    let selected = Set(selectedLists)
    let builtIn = bundledLists.map { id in
      FilterListRow(
        id: id, title: Self.title(forList: id), group: String(localized: "Built-in Lists"), isOn: selected.contains(id), isDefault: true,
        rules: ruleCount(id) ?? 0)
    }
    let custom = customLists.entries.map { entry in
      FilterListRow(
        id: entry.id, title: entry.title, group: String(localized: "Your Lists"), isOn: selected.contains(entry.id), isCustom: true,
        rules: ruleCount(entry.id) ?? 0,
        lastUpdated: customLists.updated[entry.id].map { $0.formatted(.relative(presentation: .named)) },
        source: entry.url.absoluteString,
        status: Self.status(of: entry.id, in: customLists))
    }
    return builtIn + custom
  }

  static func status(of id: String, in lists: CustomFilterLists) -> FilterListStatus {
    if lists.downloading.contains(id) { return .updating }
    if let failure = lists.failures[id] { return .failed(failure.message) }
    return .ready
  }

  func prepareRuleInputs() async -> [CoreFilterList] {
    guard await runtime.openedClient() != nil else { return [] }
    if keys.isEmpty { reload() }
    await customLists.load()
    return ruleInputs
  }

  var ruleInputs: [CoreFilterList] {
    let selected = Set(selectedLists)
    var inputs = BuiltInBlockRules.inputs(
      bundled: bundledLists,
      selected: selected,
      adsEnabled: bool(.blockingAds),
      trackersEnabled: bool(.blockingTrackers),
      cookieBannersEnabled: bool(.blockingCookieBanners)
    )
    for entry in customLists.entries where selected.contains(entry.id) {
      if let text = customLists.ruleTexts[entry.id] { inputs.append(CoreFilterList(id: entry.id, source: .filters(text: text))) }
    }
    let mine = myFilters
    if !mine.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
      inputs.append(CoreFilterList(id: LiveContentRuleSource.myFiltersId, source: .filters(text: mine)))
    }
    return Array(inputs.prefix(64))
  }

  nonisolated static func title(forList id: String) -> String {
    id.split(whereSeparator: { $0 == "-" || $0 == "_" }).map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
  }

  public var myFilters: String {
    if case .text(let text) = raw(.myFilters) { return text }
    return ""
  }

  public var trustedHosts: [String] {
    access(keyPath: \.trustedHosts)
    return SettingsBridge.hosts(raw(.blockingExemptHosts))
  }

  @discardableResult public func setTrustedHosts(_ hosts: [String]) -> Bool {
    let ok = withMutation(keyPath: \.trustedHosts) {
      setRaw(.blockingExemptHosts, SettingsBridge.hostsValue(hosts))
    }
    if ok { hooks.refreshBlocking() }
    return ok
  }

  public var siteEntries: [String: SiteEntry] { sites.sites }

  public func updateSite(_ host: String, _ change: (inout SiteEntry) -> Void) {
    let before = sites.entry(for: host, isPrivate: false)
    sites.update(host, isPrivate: false, change)
    if sites.entry(for: host, isPrivate: false).nightShade != before.nightShade { hooks.nightShadeChanged() }
  }

  public var sitePermissions: [SitePermissionRow] {
    var byHost: [String: Set<SitePermissionKind>] = [:]
    for grant in sites.grants {
      let host = SiteStore.normalize(grant.host)
      guard !host.isEmpty else { continue }
      byHost[host, default: []].formUnion(grant.permissions)
    }
    return byHost.keys.sorted().map { host in
      SitePermissionRow(host: host, kinds: SitePermissionKind.allCases.filter { byHost[host]?.contains($0) == true }.map(\.rawValue))
    }
  }

  public var engines: [SearchEngineRow] {
    runtime.client?.omnibox.engines().map { SearchEngineRow(id: $0.id, name: $0.name) } ?? []
  }

  public var syncedEngine: String? {
    guard let id = runtime.syncView?.search?.engineId else { return nil }
    return engines.first { $0.id == id }?.name
  }

  public private(set) var appIcon = AppIcon(alternateName: UIApplication.shared.alternateIconName)

  public var appVersion: String {
    AppVersionLabel.current()
  }

  public func checkPhrase(_ text: String) -> PhraseStatus {
    let check = coordinator.checkPhrase(text)
    return PhraseStatus(
      wordCount: Int(check.wordCount), expectedWords: Int(check.expectedWords), unknownWordIndexes: check.unknownWordIndexes.map(Int.init),
      isValid: check.isValid)
  }

  public func run(_ command: SettingsCommand) async -> Bool {
    switch command {
    case .syncNow:
      return await busy(.syncing) {
        await self.coordinator.cycleNow()
        return true
      }
    case .stopSyncing:
      return await busy(.stopping) { await self.coordinator.stop() }
    case .removePasswordsFromPhone:
      return vault.removeFromPhone()
    case .chooseFolder:
      guard let url = await FolderPicker.choose() else { return false }
      return await busy(.connecting) { await self.coordinator.useFolder(url) }
    case .setDeviceName(let name):
      coordinator.setDeviceName(name)
      return true
    case .usePhrase(let phrase):
      return coordinator.usePhrase(phrase)
    case .scannedCode(let text):
      let accepted = coordinator.usePhrase(text)
      scanner = accepted ? .scanning : .rejected
      return accepted
    case .clearData(let choice, let range):
      return await busy(.clearing) { await self.clear(choice.effective(for: range), range: range) }
    case .updateLists:
      return await busy(.updatingLists) {
        await self.customLists.refresh()
        self.hooks.refreshBlocking()
        return self.customLists.failures.isEmpty
      }
    case .setList(let id, let on):
      var ids = selectedLists.filter { $0 != id }
      if on { ids.append(id) }
      let ok = setRaw(.filterSelection, SettingsBridge.hostsValue(ids))
      hooks.refreshBlocking()
      return ok
    case .addList(let address):
      return await addList(address)
    case .removeList(let id):
      guard customLists.ids.contains(id) else { return false }
      customLists.remove(id)
      let ok = setRaw(.filterSelection, SettingsBridge.hostsValue(selectedLists.filter { $0 != id }))
      hooks.refreshBlocking()
      return ok
    case .revoke(let host, let kind):
      let parsed = kind.flatMap(SitePermissionKind.init(rawValue:))
      guard kind == nil || parsed != nil else { return false }
      sites.revoke(parsed, host: host)
      return true
    case .restoreDefaultLists:
      customLists.removeAll()
      let ok = setRaw(.filterSelection, .unset)
      hooks.refreshBlocking()
      return ok
    case .setMyFilters(let text):
      let ok = setRaw(.myFilters, .text(String(text.prefix(1024 * 1024))))
      hooks.refreshBlocking()
      return ok
    case .untrust(let host):
      return setTrustedHosts(trustedHosts.filter { $0 != host })
    case .setPasswordsEnabled(let on):
      return vault.setEnabled(on)
    case .setOfferToSave(let on):
      return vault.setOfferToSave(on)
    case .clearNeverSaved:
      hooks.clearNeverSaved()
      return true
    case .exportTabs:
      hooks.exportTabs()
      return true
    case .openDefaultBrowserSettings:
      guard let url = URL(string: UIApplication.openDefaultApplicationsSettingsURLString) else { return false }
      return await UIApplication.shared.open(url)
    case .setAppIcon(let icon):
      guard UIApplication.shared.supportsAlternateIcons else { return false }
      guard (try? await UIApplication.shared.setAlternateIconName(icon.alternateName)) != nil else { return false }
      appIcon = icon
      return true
    case .openInNewTab(let url):
      hooks.openPage(url)
      return true
    case .setUpAgain:
      return true
    case .setNotifications(let kind, let on):
      hooks.setNotifications(kind, on)
      return true
    case .openNotificationSettings:
      guard let url = URL(string: UIApplication.openNotificationSettingsURLString) else { return false }
      return await UIApplication.shared.open(url)
    }
  }

  private func addList(_ address: String) async -> Bool {
    listRefusal = nil
    let known = Set(bundledLists)
    switch await customLists.add(address, known: known) {
    case .failure(let refusal):
      listRefusal = refusal.message
      return false
    case .success(let id):
      var ids = selectedLists.filter { $0 != id }
      ids.append(id)
      let ok = setRaw(.filterSelection, SettingsBridge.hostsValue(ids))
      hooks.refreshBlocking()
      return ok
    }
  }

  private func busy(_ kind: SettingsBusy, _ work: () async -> Bool) async -> Bool {
    isBusy.insert(kind)
    defer { isBusy.remove(kind) }
    return await work()
  }

  private func clear(_ choice: ClearChoice, range: ClearRange) async -> Bool {
    guard let client = await runtime.openedClient() else { return false }
    let since = range.since(now: .now)
    var ok = true
    if choice.history {
      do {
        if let since {
          _ = try await client.history.deleteRange(fromMs: since.unixMilliseconds, toMs: Date.now.unixMilliseconds + 60_000)
        } else {
          _ = try await client.history.clear()
        }
      } catch {
        ok = false
      }
    }
    if choice.archive { ok = (try? runtime.applyMobile(.clearArchive)) != nil && ok }
    var types: Set<String> = []
    if choice.cache { types.formUnion([WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeFetchCache]) }
    if choice.cookies { types.formUnion(WKWebsiteDataStore.allWebsiteDataTypes().subtracting([WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache])) }
    if !types.isEmpty {
      await WKWebsiteDataStore.default().removeData(ofTypes: types, modifiedSince: since ?? .distantPast)
    }
    if choice.cache { ok = await FaviconLoader.shared.forget() && ok }
    return ok
  }
}
