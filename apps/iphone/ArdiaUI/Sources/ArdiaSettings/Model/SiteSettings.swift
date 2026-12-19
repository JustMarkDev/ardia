import ArdiaShell
import Foundation

nonisolated enum SiteSettingsTarget: Hashable, Identifiable {
  case current(PageMenuSite)
  case saved(String)

  var id: String {
    switch self {
    case .current(let site): site.host
    case .saved(let host): host
    }
  }

  var isCurrent: Bool {
    if case .current = self { return true }
    return false
  }
}

extension SettingsServices {
  func siteTargets(current: PageMenuSite?, matching query: String) -> [SiteSettingsTarget] {
    let search = query.trimmingCharacters(in: .whitespacesAndNewlines)
    var hosts = Set(siteEntries.keys)
    hosts.formUnion(trustedHosts.map(SiteStore.normalize))
    hosts.formUnion(sitePermissions.map { SiteStore.normalize($0.host) })
    hosts.remove("")
    var targets: [SiteSettingsTarget] = []
    if let current, !current.isPrivate {
      hosts.remove(SiteStore.normalize(current.host))
      targets.append(.current(current))
    }
    targets.append(contentsOf: hosts.sorted().map(SiteSettingsTarget.saved))
    return search.isEmpty ? targets : targets.filter { $0.id.localizedCaseInsensitiveContains(search) }
  }

  func savedSite(_ host: String, dark: Bool) -> SiteFacts {
    let entry = siteEntries[host] ?? SiteEntry()
    let shade = entry.nightShade ?? SiteNightShade(rawValue: choice(.nightShade, as: NightShadeMode.self).rawValue) ?? .disabled
    let zoom = (entry.pageZoom.flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? 1) * 100
    let percent = SiteFacts.standardZoomSteps.min { abs(Double($0) - zoom) < abs(Double($1) - zoom) } ?? 100
    let permissions = sitePermissions.first { $0.host == host }?.kinds.compactMap(SitePermissionKind.init(rawValue:)) ?? []
    return SiteFacts(
      host: host, nightShade: shade == .always || (shade == .automatic && dark),
      zoomPercent: percent, desktopSite: entry.desktopSite == true, permissions: permissions)
  }

  func performSavedSiteAction(_ action: PageMenuAction, host: String) {
    switch action {
    case .setBlockers(let on):
      guard let hosts = SiteBlockers.setting(on, for: host, in: trustedHosts) else { return }
      _ = setTrustedHosts(hosts)
    case .setNightShade(let on):
      updateSite(host) { $0.nightShade = on ? .always : .disabled }
    case .setZoom(let percent):
      guard SiteFacts.standardZoomSteps.contains(percent) else { return }
      updateSite(host) { $0.pageZoom = percent == 100 ? nil : Double(percent) / 100 }
    case .setDesktopSite(let on):
      updateSite(host) { $0.desktopSite = on ? true : nil }
    case .revoke(let kind):
      Task { _ = await run(.revoke(host: host, kind: kind.rawValue)) }
    default: break
    }
  }

  func hasSavedSite(_ host: String) -> Bool {
    let key = SiteStore.normalize(host)
    guard !key.isEmpty else { return false }
    return siteEntries[key] != nil
      || trustedHosts.contains { SiteStore.normalize($0) == key }
      || sitePermissions.contains { SiteStore.normalize($0.host) == key }
  }

  @discardableResult func deleteSavedSite(_ host: String) async -> Bool {
    let key = SiteStore.normalize(host)
    guard !key.isEmpty else { return false }
    let remaining = trustedHosts.filter { SiteStore.normalize($0) != key }
    if remaining != trustedHosts, !setTrustedHosts(remaining) { return false }
    updateSite(key) { $0 = SiteEntry() }
    if sitePermissions.contains(where: { SiteStore.normalize($0.host) == key }) {
      return await run(.revoke(host: key, kind: nil))
    }
    return true
  }
}
