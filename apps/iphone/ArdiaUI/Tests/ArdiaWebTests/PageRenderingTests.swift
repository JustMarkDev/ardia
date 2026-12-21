#if canImport(UIKit) && canImport(WebKit)
import ArdiaShell
import Foundation
import Observation
import Synchronization
import Testing
import WebKit
@testable import ArdiaWeb

@Suite struct PageRenderingTests {
  @Test func webViewCreationInvalidatesAnEmptyPageSlotBeforeNavigation() {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "test", isPrivate: true, url: nil, title: "", session: session)
    let changed = Mutex(false)
    let initial = withObservationTracking {
      tab.webView
    } onChange: {
      changed.withLock { $0 = true }
    }
    #expect(initial == nil)
    tab.makeLive()
    let observed = changed.withLock { $0 }
    #expect(observed)
    #expect(tab.webView != nil)
    #expect(!tab.state.hasPainted)
    tab.discard()
    #expect(!tab.state.isLoaded)
  }

  @Test func freshHTTPSStaysNeutralUntilEachWebViewCommits() throws {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "test", isPrivate: true, url: nil, title: "", session: session)
    defer { tab.discard() }
    let url = try #require(URL(string: "https://a.test"))
    tab.makeLive()
    let view = try #require(tab.webView)
    tab.webView(view, didStartProvisionalNavigation: nil)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .none)
    let httpURL = try #require(URL(string: "http://a.test"))
    tab.updateSecurity(url: httpURL, hasOnlySecureContent: false)
    #expect(tab.state.security == .notSecure)
    tab.webView(view, didCommit: nil)
    #expect(tab.state.security == .none)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .notSecure)

    tab.unload()
    tab.makeLive()
    let replacement = try #require(tab.webView)
    tab.webView(replacement, didStartProvisionalNavigation: nil)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .none)
  }

  @Test(arguments: [("b.test", PageSecurity.secure), ("a.test:8443", .secure), ("a.test:443", .notSecure)])
  func certificateRetryKeepsSecurityWithTheDisplayedAddress(host: String, expected: PageSecurity) throws {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "retry", isPrivate: true, url: nil, title: "", session: session)
    defer { tab.discard() }
    tab.makeLive()
    let view = try #require(tab.webView)
    let current = try #require(URL(string: "https://a.test/current"))
    tab.webView(view, didStartProvisionalNavigation: nil)
    tab.webView(view, didCommit: nil)
    tab.state.url = current
    tab.updateSecurity(url: current, hasOnlySecureContent: true)
    #expect(tab.state.shownSecurity == .secure)

    let failed = try #require(URL(string: "https://\(host)/failed"))
    let failure = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted, failingURL: failed, hasCertificate: true))
    tab.showFailure(failure, certificate: Data([1, 2, 3]))
    #expect(tab.state.shownSecurity == .notSecure)
    #expect(tab.acceptCertificateException() == failed)
    #expect(tab.state.failure == nil)
    #expect(tab.state.barHost == "a.test")
    #expect(tab.state.shownSecurity == expected)

    tab.webView(view, didStartProvisionalNavigation: nil)
    tab.webView(view, didFailProvisionalNavigation: nil, withError: URLError(.cancelled))
    #expect(tab.state.url == current)
    #expect(tab.state.shownSecurity == expected)
    #expect(tab.state.spokenAddress == PageHost.spoken(host: "a.test", incognito: true, notSecure: expected.isNotSecure))
    #expect(session.certificateExceptions.covers(failed, isPrivate: true))
  }

  @Test func visitingDespiteCertificateWarnsOnlyMatchingPendingPages() throws {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    func pending(_ id: String, _ url: String, isPrivate: Bool = true) -> WebTab {
      session.tab(for: CoreTab(id: id, url: url, title: "", isPrivate: isPrivate, lastActiveMs: 1))
    }
    let url = try #require(URL(string: "https://a.test/failed"))
    let tab = pending("retry", "https://redirect.test")
    let sibling = pending("sibling", "https://a.test:443/other")
    let otherHost = pending("host", "https://b.test")
    let otherPort = pending("port", "https://a.test:8443")
    let otherProfile = pending("profile", url.absoluteString, isPrivate: false)
    let peek = WebTab(id: "peek", isPrivate: true, url: url, title: "", session: session, isPeek: true)
    session.peek = PagePeek(id: UUID(), tab: peek, sourceID: tab.id)
    let failure = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted, failingURL: url, hasCertificate: true))
    tab.showFailure(failure, certificate: Data([1, 2, 3]))
    #expect(tab.state.security == .none)
    #expect(tab.state.shownSecurity == .notSecure)
    #expect(sibling.state.security == .none)

    tab.visitDespiteCertificate()

    #expect(tab.state.failure == nil)
    #expect(tab.state.url == url)
    #expect(tab.state.shownSecurity == .notSecure)
    #expect(sibling.state.shownSecurity == .notSecure)
    #expect(peek.state.shownSecurity == .notSecure)
    #expect(otherHost.state.security == .none)
    #expect(otherPort.state.security == .none)
    #expect(otherProfile.state.security == .none)

    sibling.load(try #require(otherHost.state.url))
    #expect(sibling.state.shownSecurity == .none)
    #expect(sibling.state.spokenAddress == otherHost.state.spokenAddress)
  }

  @Test(arguments: [false, true])
  func browsingPreservesAutomaticLinksAndJavaScript(isPrivate: Bool) throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: directory), downloads: DownloadCenter(directory: directory), sessions: SessionStateStore(directory: directory))
    let configuration = session.configuration(isPrivate: isPrivate)
    #expect(configuration.dataDetectorTypes == [.phoneNumber, .address, .calendarEvent, .trackingNumber, .flightNumber])
    #expect(configuration.defaultWebpagePreferences.allowsContentJavaScript)
    #expect(configuration.websiteDataStore.isPersistent != isPrivate)
    #if DEBUG
    session.skipDataDetection = true
    #expect(session.configuration(isPrivate: isPrivate).dataDetectorTypes.isEmpty)
    #endif
  }
}
#endif
