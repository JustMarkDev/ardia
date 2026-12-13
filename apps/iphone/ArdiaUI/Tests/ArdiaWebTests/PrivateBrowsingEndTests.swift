#if canImport(UIKit) && canImport(WebKit)
import ArdiaShell
import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct PrivateBrowsingEndTests {
  @Test func `ending private browsing forgets private Night Shade choices even before a private page loaded`() throws {
    let suite = "private-end-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let directory = FileManager.default.temporaryDirectory.appending(path: suite, directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    let sites = SiteStore(defaults: defaults)
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: directory), downloads: DownloadCenter(directory: directory), sessions: SessionStateStore(directory: directory))
    session.sites = sites
    sites.setNightShade(.always, for: "example.com", isPrivate: true)
    sites.setNightShade(.disabled, for: "kept.example", isPrivate: false)
    let normalOnly = CoreTabsSnapshot(revision: 2, tabs: [
      CoreTab(id: "a", url: "https://kept.example/", title: "Kept", isPrivate: false, lastActiveMs: 1),
    ], selectedId: "a")
    session.sync(with: normalOnly)
    #expect(sites.nightShade(for: "example.com", isPrivate: true, default: .automatic) == .automatic)
    #expect(sites.nightShade(for: "kept.example", isPrivate: false, default: .automatic) == .disabled)
  }
}
#endif
