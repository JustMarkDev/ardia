import Foundation
import Observation

nonisolated public enum SiteNightShade: String, Codable, Hashable, Sendable, CaseIterable {
  case disabled
  case automatic
  case always
}

nonisolated public struct SiteEntry: Codable, Hashable, Sendable {
  public var pageZoom: Double?
  public var desktopSite: Bool?
  public var nightShade: SiteNightShade?
  public var appLinks: String?

  public init(pageZoom: Double? = nil, desktopSite: Bool? = nil, nightShade: SiteNightShade? = nil, appLinks: String? = nil) {
    self.pageZoom = pageZoom
    self.desktopSite = desktopSite
    self.nightShade = nightShade
    self.appLinks = appLinks
  }

  public var isEmpty: Bool { pageZoom == nil && desktopSite == nil && nightShade == nil && appLinks == nil }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    pageZoom = try? container.decodeIfPresent(Double.self, forKey: .pageZoom)
    desktopSite = try? container.decodeIfPresent(Bool.self, forKey: .desktopSite)
    nightShade = try? container.decodeIfPresent(SiteNightShade.self, forKey: .nightShade)
    appLinks = try? container.decodeIfPresent(String.self, forKey: .appLinks)
  }
}

nonisolated public struct SiteGrant: Codable, Hashable, Sendable, Identifiable {
  public var origin: String
  public var host: String
  public var permissions: Set<SitePermissionKind>
  public var grantedAt: Date

  public var id: String { origin }

  public init(origin: String, host: String, permissions: Set<SitePermissionKind>, grantedAt: Date) {
    self.origin = origin
    self.host = host
    self.permissions = permissions
    self.grantedAt = grantedAt
  }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    origin = try container.decode(String.self, forKey: .origin)
    host = try container.decode(String.self, forKey: .host)
    let raw = (try? container.decode([String].self, forKey: .permissions)) ?? []
    permissions = Set(raw.compactMap(SitePermissionKind.init(rawValue:)))
    grantedAt = (try? container.decode(Date.self, forKey: .grantedAt)) ?? .distantPast
  }
}

@Observable
public final class SiteStore {
  public static let suiteName = "ardia.phone.pages"
  static let sitesKey = "browsing.sites"
  static let permissionsKey = "browsing.sitePermissions"
  public static let siteLimit = 500
  public static let grantLimit = 200
  nonisolated static let longestHost = 253

  public private(set) var sites: [String: SiteEntry]
  public private(set) var grants: [SiteGrant]
  public private(set) var revision = 0
  private var privateSites: [String: SiteEntry] = [:]

  @ObservationIgnored private let defaults: UserDefaults
  @ObservationIgnored private let now: () -> Date

  public init(defaults: UserDefaults = UserDefaults(suiteName: SiteStore.suiteName) ?? .standard, now: @escaping () -> Date = Date.init) {
    self.defaults = defaults
    self.now = now
    let decoder = JSONDecoder()
    let storedSites = defaults.data(forKey: Self.sitesKey).flatMap { try? decoder.decode([String: SiteEntry].self, from: $0) } ?? [:]
    var cleanSites: [String: SiteEntry] = [:]
    for (host, entry) in storedSites {
      let key = Self.normalize(host)
      if !key.isEmpty, !entry.isEmpty, cleanSites.count < Self.siteLimit { cleanSites[key] = entry }
    }
    sites = cleanSites
    let storedGrants = defaults.data(forKey: Self.permissionsKey).flatMap { try? decoder.decode([SiteGrant].self, from: $0) } ?? []
    grants = Self.sorted(Array(storedGrants.filter { !$0.permissions.isEmpty && !$0.origin.isEmpty }.prefix(Self.grantLimit)))
  }

  nonisolated public static func normalize(_ host: String) -> String {
    var key = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: ".").union(.whitespacesAndNewlines))
    while key.hasPrefix("www.") { key.removeFirst(4) }
    guard key.utf8.count <= longestHost, !key.contains(where: { $0 == "/" || $0 == " " }) else { return "" }
    return key
  }

  nonisolated public static func origin(scheme: String, host: String, port: Int?) -> String {
    let scheme = scheme.lowercased()
    let defaultPort = scheme == "https" ? 443 : scheme == "http" ? 80 : 0
    let base = "\(scheme)://\(host.lowercased())"
    guard let port, port != 0, port != defaultPort else { return base }
    return "\(base):\(port)"
  }

  public func entry(for host: String, isPrivate: Bool) -> SiteEntry {
    let key = Self.normalize(host)
    guard !key.isEmpty else { return SiteEntry() }
    if isPrivate, let entry = privateSites[key] { return entry }
    return sites[key] ?? SiteEntry()
  }

  public func nightShade(for host: String, isPrivate: Bool, default fallback: SiteNightShade) -> SiteNightShade {
    entry(for: host, isPrivate: isPrivate).nightShade ?? fallback
  }

  public func setNightShade(_ mode: SiteNightShade?, for host: String, isPrivate: Bool) {
    update(host, isPrivate: isPrivate) { $0.nightShade = mode }
  }

  public func endPrivateBrowsing() {
    guard !privateSites.isEmpty else { return }
    privateSites.removeAll()
    revision += 1
  }

  public func update(_ host: String, isPrivate: Bool, _ change: (inout SiteEntry) -> Void) {
    let key = Self.normalize(host)
    guard !key.isEmpty else { return }
    if isPrivate {
      var value = entry(for: key, isPrivate: true)
      let before = value
      change(&value)
      guard value != before else { return }
      privateSites[key] = value
      revision += 1
      return
    }
    var value = sites[key] ?? SiteEntry()
    let before = value
    change(&value)
    guard value != before else { return }
    var next = sites
    next[key] = value.isEmpty ? nil : value
    if next.count > Self.siteLimit, let drop = next.keys.sorted().first(where: { $0 != key }) { next[drop] = nil }
    sites = next
    revision += 1
    if let data = try? JSONEncoder().encode(next) { defaults.set(data, forKey: Self.sitesKey) }
  }

  public func permissions(for host: String) -> [SitePermissionKind] {
    let key = Self.normalize(host)
    guard !key.isEmpty else { return [] }
    let granted = grants.filter { Self.normalize($0.host) == key }.reduce(into: Set<SitePermissionKind>()) { $0.formUnion($1.permissions) }
    return SitePermissionKind.allCases.filter(granted.contains)
  }

  public func allows(_ needed: Set<SitePermissionKind>, origin: String) -> Bool {
    guard !needed.isEmpty, let grant = grants.first(where: { $0.origin == origin }) else { return false }
    return needed.isSubset(of: grant.permissions)
  }

  public func allow(_ granted: Set<SitePermissionKind>, origin: String, host: String) {
    guard !granted.isEmpty, !origin.isEmpty, !Self.normalize(host).isEmpty else { return }
    var next = grants
    if let index = next.firstIndex(where: { $0.origin == origin }) {
      next[index].permissions.formUnion(granted)
      next[index].grantedAt = now()
    } else {
      next.append(SiteGrant(origin: origin, host: host.lowercased(), permissions: granted, grantedAt: now()))
    }
    if next.count > Self.grantLimit, let oldest = next.filter({ $0.origin != origin }).min(by: { $0.grantedAt < $1.grantedAt }) {
      next.removeAll { $0.origin == oldest.origin }
    }
    save(next)
  }

  public func revoke(_ kind: SitePermissionKind?, host: String) {
    let key = Self.normalize(host)
    guard !key.isEmpty else { return }
    var next: [SiteGrant] = []
    for var grant in grants {
      if Self.normalize(grant.host) == key {
        if let kind { grant.permissions.remove(kind) } else { grant.permissions.removeAll() }
      }
      if !grant.permissions.isEmpty { next.append(grant) }
    }
    guard next != grants else { return }
    save(next)
  }

  private func save(_ next: [SiteGrant]) {
    grants = Self.sorted(next)
    revision += 1
    if let data = try? JSONEncoder().encode(grants) { defaults.set(data, forKey: Self.permissionsKey) }
  }

  private static func sorted(_ list: [SiteGrant]) -> [SiteGrant] {
    list.sorted { $0.host == $1.host ? $0.origin < $1.origin : $0.host < $1.host }
  }
}
