import Foundation

nonisolated public struct SiteBlockers {
  public let enabled: Bool
  public let inherited: Bool

  public init(host: String, trustedHosts: [String]) {
    let key = SiteStore.normalize(host)
    var direct = false
    var inherited = false
    for trusted in trustedHosts {
      let parent = SiteStore.normalize(trusted)
      guard !parent.isEmpty else { continue }
      if key == parent { direct = true }
      if key.hasSuffix("." + parent) {
        inherited = true
        break
      }
    }
    self.inherited = inherited
    enabled = !direct && !inherited
  }

  public static func setting(_ enabled: Bool, for host: String, in trustedHosts: [String]) -> [String]? {
    let key = SiteStore.normalize(host)
    guard !key.isEmpty, !SiteBlockers(host: host, trustedHosts: trustedHosts).inherited else { return nil }
    var hosts = trustedHosts.filter { SiteStore.normalize($0) != key }
    if !enabled { hosts.append(host) }
    return hosts
  }
}
