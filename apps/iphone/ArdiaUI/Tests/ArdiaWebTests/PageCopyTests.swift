import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct PageFailureTests {
  @Test func `cancelled loads and interrupted frames are not failures`() {
    #expect(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorCancelled, failingURL: nil, hasCertificate: false) == nil)
    #expect(PageFailure.from(domain: "WebKitErrorDomain", code: 102, failingURL: nil, hasCertificate: false) == nil)
    #expect(PageFailure.from(domain: "WebKitErrorDomain", code: 204, failingURL: nil, hasCertificate: false) == nil)
  }

  @Test func `a bad certificate names the host and offers a visit only with certificate bytes`() throws {
    let url = URL(string: "https://expired.badssl.com/")
    let failure = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateHasBadDate, failingURL: url, hasCertificate: true))
    #expect(failure.kind == .notPrivate)
    #expect(failure.title == "This Connection Is Not Private")
    #expect(failure.message.contains("“expired.badssl.com”"))
    #expect(failure.canVisitAnyway)
    #expect(failure.symbol == "globe")
    let withoutBytes = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted, failingURL: url, hasCertificate: false))
    #expect(!withoutBytes.canVisitAnyway)
    let handshake = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorSecureConnectionFailed, failingURL: url, hasCertificate: true))
    #expect(!handshake.canVisitAnyway)
  }

  @Test func `a certificate failure without a host uses the generic wording`() throws {
    let failure = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted, failingURL: nil, hasCertificate: true))
    #expect(failure.message.contains("the site you asked for"))
    #expect(!failure.canVisitAnyway)
  }

  @Test(arguments: [
    (NSURLErrorNotConnectedToInternet, "Your iPhone isn’t connected to the internet."),
    (NSURLErrorCannotFindHost, "The server can’t be found. Check the address and try again."),
    (NSURLErrorTimedOut, "The server took too long to respond. Try again later."),
    (NSURLErrorNetworkConnectionLost, "The server stopped responding. Try again later."),
    (NSURLErrorAppTransportSecurityRequiresSecureConnection, "This page needs a secure connection, and the site doesn’t offer one."),
    (NSURLErrorBadURL, "Something went wrong while loading this page. Try again."),
  ])
  func `network failures use the spec's messages`(code: Int, message: String) throws {
    let failure = try #require(PageFailure.from(domain: NSURLErrorDomain, code: code, failingURL: URL(string: "https://a.test"), hasCertificate: false))
    #expect(failure.message == message)
    #expect(failure.title == "This Webpage Couldn’t Load")
    #expect(failure.retriesWhenOnline)
  }

  @Test func `offline uses the wifi symbol and a crash the warning symbol`() throws {
    let offline = try #require(PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorNotConnectedToInternet, failingURL: nil, hasCertificate: false))
    #expect(offline.symbol == "wifi.slash")
    #expect(PageFailure.crashed.symbol == "exclamationmark.triangle")
    #expect(!PageFailure.crashed.retriesWhenOnline)
  }
}

@Suite struct PageSecurityTests {
  @Test func `before the first commit HTTPS is neutral but HTTP and certificate exceptions warn`() {
    let https = URL(string: "https://a.test")
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: true) == .none)
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: true, hasCertificateException: false, beforeFirstCommit: true) == .none)
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: false, hasCertificateException: true, beforeFirstCommit: true) == .notSecure)
    #expect(PageSecurity.of(url: URL(string: "http://a.test"), hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: true) == .notSecure)
  }

  @Test func `after commit HTTP, mixed content and certificate exceptions are Not Secure`() {
    let https = URL(string: "https://a.test")
    #expect(PageSecurity.of(url: URL(string: "http://a.test"), hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: false) == .notSecure)
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: false) == .notSecure)
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: true, hasCertificateException: true, beforeFirstCommit: false) == .notSecure)
    #expect(PageSecurity.of(url: https, hasOnlySecureContent: true, hasCertificateException: false, beforeFirstCommit: false) == .secure)
    #expect(PageSecurity.of(url: URL(string: "about:blank"), hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: false) == .none)
    #expect(PageSecurity.of(url: nil, hasOnlySecureContent: false, hasCertificateException: false, beforeFirstCommit: false) == .none)
  }

  @Test func `page tone splits at the luminance where black and white text read equally`() {
    #expect(PageTone.of(red: 0, green: 0, blue: 0) == .dark)
    #expect(PageTone.of(red: 1, green: 1, blue: 1) == .light)
    #expect(PageTone.of(red: 0.13, green: 0.36, blue: 0.86) == .dark)
    #expect(PageTone.of(red: 0.86, green: 0.15, blue: 0.24) == .dark)
    #expect(PageTone.of(red: 0.9, green: 0.85, blue: 0.3) == .light)
    #expect(PageTone.luminance(red: .nan, green: 2, blue: -1) == 0.7152)
  }

  @Test func `the bar shows the host without www, then the title, then New Tab`() {
    #expect(PageHost.barText(url: URL(string: "https://www.example.com/a"), title: "T") == "example.com")
    #expect(PageHost.barText(url: URL(string: "http://127.0.0.1:8000/"), title: "") == "127.0.0.1")
    #expect(PageHost.barText(url: nil, title: "  Title ") == "Title")
    #expect(PageHost.barText(url: nil, title: "") == "New Tab")
    #expect(PageHost.spoken(host: "a.com", incognito: true, notSecure: true) == "Incognito, Not Secure, a.com")
    #expect(PageHost.spoken(host: "a.com", incognito: false, notSecure: false) == "a.com")
  }
}

@Suite struct PageRequestTests {
  @Test func `page dialogs are titled by host or This Page Says`() {
    #expect(PageRequestCopy.make(.alert(message: "Hi"), host: "a.com").title == "a.com")
    let alert = PageRequestCopy.make(.alert(message: "Hi"), host: "")
    #expect(alert.title == "This Page Says")
    #expect(alert.cancel == nil)
    #expect(alert.confirm == "OK")
    let prompt = PageRequestCopy.make(.prompt(message: "Name?", defaultText: "Ann"), host: "a.com")
    #expect(prompt.field == .text(defaultValue: "Ann"))
    #expect(prompt.cancel == "Cancel")
  }

  @Test func `permission and download prompts use the spec's copy`() throws {
    #expect(PageRequestCopy.make(.capture(camera: true, microphone: true), host: "a.com").title == "“a.com” Would Like to Access the Camera and Microphone")
    #expect(PageRequestCopy.make(.capture(camera: false, microphone: true), host: "a.com").title == "“a.com” Would Like to Access the Microphone")
    let location = PageRequestCopy.make(.location, host: "a.com")
    #expect(location.title == "“a.com” Would Like to Use Your Current Location")
    #expect(location.cancel == "Don’t Allow")
    let download = PageRequestCopy.make(.download(fileName: "a.pdf", canView: true), host: "a.com")
    #expect(download.title == "Download “a.pdf”?")
    #expect(download.alternative == "View")
    let url = try #require(URL(string: "tel:5551234"))
    let call = PageRequestCopy.make(.openExternal(url: url, app: .phone), host: "a.com")
    #expect(call.title == "Open in “Phone”?")
    #expect(call.message == "5551234")
  }

  @Test func `sign in copy follows retry, plain http and secure realms`() {
    #expect(PageRequestCopy.make(.httpAuthentication(realm: "r", isProxy: false, failedBefore: true, isSecure: true), host: "a.com").message?.hasPrefix("The user name") == true)
    #expect(PageRequestCopy.make(.httpAuthentication(realm: "r", isProxy: false, failedBefore: false, isSecure: false), host: "a.com").message == "Your password will be sent unencrypted.")
    let secure = PageRequestCopy.make(.httpAuthentication(realm: "Staff", isProxy: false, failedBefore: false, isSecure: true), host: "a.com")
    #expect(secure.message == "Your login information will be sent securely to “Staff”.")
    #expect(secure.title == "Sign In to “a.com”")
    #expect(secure.field == .credentials)
    #expect(PageRequestCopy.make(.httpAuthentication(realm: nil, isProxy: true, failedBefore: false, isSecure: true), host: "p").title == "Proxy Sign In")
  }

  @Test func `page text is cleaned of control and bidi characters and capped`() {
    #expect(PageRequestCopy.clean("a\u{202E}b\u{0007}c\nd") == "abc\nd")
    let long = PageRequestCopy.clean(String(repeating: "x", count: 5000))
    #expect(long.count == PageRequestCopy.longestMessage)
    #expect(long.hasSuffix("…"))
  }

  @Test func `a request is answered exactly once`() {
    var answers: [String] = []
    let request = PageRequest(kind: .confirm(message: "?"), host: "a.com") { answer in
      if case .accepted = answer { answers.append("yes") } else { answers.append("no") }
    }
    request.answer(.accepted)
    request.answer(.declined)
    request.cancel()
    #expect(answers == ["yes"])
    #expect(request.isAnswered)
  }

  @Test func `a dropped request is declined so WebKit's completion handler always runs`() {
    var answers = 0
    do {
      _ = PageRequest(kind: .alert(message: "x"), host: "") { _ in answers += 1 }
    }
    #expect(answers == 1)
  }

  @Test func `the queue holds a bounded number of requests and cancels the rest`() {
    let page = PageState(tabID: "t", isPrivate: false)
    var declined = 0
    for _ in 0..<(PageRequestLimits.queued + 3) {
      page.enqueue(PageRequest(kind: .alert(message: "spam"), host: "a") { answer in
        if case .declined = answer { declined += 1 }
      })
    }
    #expect(page.requests.count == PageRequestLimits.queued)
    #expect(declined == 3)
    #expect(page.request == nil)
    page.isLive = true
    let first = page.request
    #expect(first != nil)
    if let first { page.finish(first, with: .accepted) }
    #expect(page.requests.count == PageRequestLimits.queued - 1)
    page.cancelRequests()
    #expect(page.requests.isEmpty)
    #expect(declined == 3 + PageRequestLimits.queued - 1)
  }
}
