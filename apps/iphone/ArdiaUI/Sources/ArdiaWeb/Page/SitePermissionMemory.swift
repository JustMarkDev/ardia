import ArdiaShell
import Foundation

nonisolated public struct SitePermissionOrigin: Hashable, Sendable {
  public let origin: String
  public let host: String

  public init?(scheme: String, host: String, port: Int) {
    guard scheme.lowercased() == "https", !SiteStore.normalize(host).isEmpty else { return nil }
    self.origin = SiteStore.origin(scheme: scheme, host: host, port: port == 0 ? nil : port)
    self.host = host.lowercased()
  }
}

@MainActor public struct SitePermissionMemory {
  public let sites: SiteStore?

  public init(sites: SiteStore?) {
    self.sites = sites
  }

  public static func kinds(camera: Bool, microphone: Bool) -> Set<SitePermissionKind> {
    var kinds: Set<SitePermissionKind> = []
    if camera { kinds.insert(.camera) }
    if microphone { kinds.insert(.microphone) }
    return kinds
  }

  public func isRemembered(_ kinds: Set<SitePermissionKind>, for origin: SitePermissionOrigin, isPrivate: Bool) -> Bool {
    guard !isPrivate, let sites else { return false }
    return sites.allows(kinds, origin: origin.origin)
  }

  public func remember(_ kinds: Set<SitePermissionKind>, for origin: SitePermissionOrigin, isPrivate: Bool) {
    guard !isPrivate else { return }
    sites?.allow(kinds, origin: origin.origin, host: origin.host)
  }
}

@MainActor public struct SiteZoomMemory {
  public let sites: SiteStore?

  public init(sites: SiteStore?) {
    self.sites = sites
  }

  public func zoom(for host: String?, isPrivate: Bool) -> PageZoom {
    guard let host, let sites else { return .standard }
    return PageZoom(scale: sites.entry(for: host, isPrivate: isPrivate).pageZoom)
  }

  public func store(_ zoom: PageZoom, for host: String?, isPrivate: Bool) {
    guard let host, let sites else { return }
    sites.update(host, isPrivate: isPrivate) { $0.pageZoom = zoom.storedScale }
  }
}
