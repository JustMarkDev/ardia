import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct ScrollDirectionTrackerTests {
  @Test func `the bar folds only after 24 points of travel down and returns after 24 up`() {
    var tracker = ScrollDirectionTracker()
    let result1 = tracker.offer(offset: 20, contentHeight: 3000, viewportHeight: 800)
    #expect(result1 == nil)
    let result2 = tracker.offer(offset: 30, contentHeight: 3000, viewportHeight: 800)
    #expect(result2 == .down)
    let result3 = tracker.offer(offset: 400, contentHeight: 3000, viewportHeight: 800)
    #expect(result3 == nil)
    let result4 = tracker.offer(offset: 380, contentHeight: 3000, viewportHeight: 800)
    #expect(result4 == nil)
    let result5 = tracker.offer(offset: 370, contentHeight: 3000, viewportHeight: 800)
    #expect(result5 == .up)
  }

  @Test func `expanding mid-page keeps the bar open until the next downward scroll crosses the threshold`() {
    var tracker = ScrollDirectionTracker()
    #expect(tracker.offer(offset: 500, contentHeight: 3000, viewportHeight: 800) == .down)
    tracker.reset(offset: 500)
    #expect(tracker.offer(offset: 485, contentHeight: 3000, viewportHeight: 800, velocity: -100) == nil)
    #expect(tracker.direction == .up)
    #expect(tracker.offer(offset: 509, contentHeight: 3000, viewportHeight: 800) == nil)
    #expect(tracker.offer(offset: 510, contentHeight: 3000, viewportHeight: 800) == .down)
  }

  @Test(arguments: [ScrollDirection.up, .down], [240, 900, 0, -80, .nan, .infinity, -.infinity] as [Double])
  func `reset and reanchor measure travel from the new offset`(initial: ScrollDirection, offset: Double) {
    var seed = ScrollDirectionTracker()
    if initial == .down {
      _ = seed.offer(offset: 500, contentHeight: 3000, viewportHeight: 800)
    } else {
      seed.reset(offset: 500)
    }
    for reset in [true, false] {
      var anchored = seed
      if reset {
        anchored.reset(offset: offset)
      } else {
        anchored.reanchor(offset: offset)
        if !offset.isFinite { #expect(anchored == seed) }
      }
      let direction: ScrollDirection = reset ? .up : initial
      let opposite: ScrollDirection = direction == .up ? .down : .up
      let anchor = offset.isFinite ? max(0, offset) : (reset ? 0.0 : 500.0)
      #expect(anchored.direction == direction)
      for travel in [23.0, 24.0, 25.0] {
        var tracker = anchored
        let atTop = direction == .down && anchor == 0
        let sample = direction == .up ? anchor + travel : (atTop ? 36 : anchor) - travel
        let change = tracker.offer(offset: sample, contentHeight: 3000, viewportHeight: 800, velocity: atTop ? -300 : 0)
        let expected = travel > 24 ? opposite : nil
        #expect(change == expected, "reset=\(reset) travel=\(travel)")
        #expect(tracker.direction == (expected ?? direction))
      }
    }
  }

  @Test func `reversing after a jump measures upward travel from the new high point`() {
    var tracker = ScrollDirectionTracker()
    #expect(tracker.offer(offset: 2000, contentHeight: 3000, viewportHeight: 800) == .down)
    tracker.reanchor(offset: 500)
    #expect(tracker.offer(offset: 505, contentHeight: 3000, viewportHeight: 800) == nil)
    #expect(tracker.offer(offset: 481, contentHeight: 3000, viewportHeight: 800) == nil)
    #expect(tracker.offer(offset: 480, contentHeight: 3000, viewportHeight: 800) == .up)
  }

  @Test func `velocity projects the travel so a flick folds early`() {
    var tracker = ScrollDirectionTracker()
    let result6 = tracker.offer(offset: 5, contentHeight: 3000, viewportHeight: 800, velocity: 400)
    #expect(result6 == .down)
  }

  @Test func `the top and the end of the page show the bar, and a short page never folds`() {
    var tracker = ScrollDirectionTracker()
    _ = tracker.offer(offset: 100, contentHeight: 3000, viewportHeight: 800)
    #expect(tracker.direction == .down)
    let result7 = tracker.offer(offset: 2200, contentHeight: 3000, viewportHeight: 800)
    #expect(result7 == .up)
    _ = tracker.offer(offset: 1000, contentHeight: 3000, viewportHeight: 800)
    let result8 = tracker.offer(offset: 1100, contentHeight: 3000, viewportHeight: 800)
    #expect(result8 == .down)
    let result9 = tracker.offer(offset: 0, contentHeight: 3000, viewportHeight: 800)
    #expect(result9 == .up)
    var short = ScrollDirectionTracker()
    let result10 = short.offer(offset: 50, contentHeight: 700, viewportHeight: 800)
    #expect(result10 == nil)
    #expect(short.direction == .up)
  }

  @Test func `bad geometry is ignored`() {
    var tracker = ScrollDirectionTracker()
    let result11 = tracker.offer(offset: .nan, contentHeight: 3000, viewportHeight: 800)
    #expect(result11 == nil)
    let result12 = tracker.offer(offset: 100, contentHeight: .infinity, viewportHeight: 800)
    #expect(result12 == nil)
    let result13 = tracker.offer(offset: 100, contentHeight: 3000, viewportHeight: 800, velocity: .nan)
    #expect(result13 == .down)
  }

  @Test func `obscured top inset normalizes top offset while preserving UIKit scroll range at the bottom`() {
    var tracker = ScrollDirectionTracker()
    let atTop = ScrollMetrics.measure(contentOffsetY: -62, boundsHeight: 874, adjustedTop: 0, adjustedBottom: 0, obscuredTop: 62)
    #expect(atTop.offset == 0)
    #expect(atTop.viewport == 812)
    #expect(tracker.offer(offset: atTop.offset, contentHeight: 2000, viewportHeight: atTop.viewport) == nil)
    let scrolled = ScrollMetrics.measure(contentOffsetY: -30, boundsHeight: 874, adjustedTop: 0, adjustedBottom: 0, obscuredTop: 62)
    #expect(scrolled.offset == 32)
    #expect(tracker.offer(offset: scrolled.offset, contentHeight: 2000, viewportHeight: scrolled.viewport) == .down)
    let nearBottom = ScrollMetrics.measure(contentOffsetY: 1100, boundsHeight: 874, adjustedTop: 62, adjustedBottom: 0, obscuredTop: 62)
    #expect(nearBottom.offset == 1162)
    #expect(tracker.offer(offset: nearBottom.offset, contentHeight: 2000, viewportHeight: nearBottom.viewport) == nil)
    let atBottom = ScrollMetrics.measure(contentOffsetY: 1126, boundsHeight: 874, adjustedTop: 62, adjustedBottom: 0, obscuredTop: 62)
    #expect(atBottom.offset == 1188)
    #expect(tracker.offer(offset: atBottom.offset, contentHeight: 2000, viewportHeight: atBottom.viewport) == .up)
  }
}

@Suite struct PageProcessRecoveryTests {
  @Test func `a shown page reloads once, and a second crash right after shows the failure`() {
    var recovery = PageProcessRecovery()
    let result14 = recovery.processEnded(shown: true, at: 0)
    #expect(result14 == .reload)
    recovery.reloadStarted()
    let result15 = recovery.loadFinished(at: 1)
    #expect(result15)
    let result16 = recovery.processEnded(shown: true, at: 20)
    #expect(result16 == .showFailure)
    #expect(recovery.showsFailure)
  }

  @Test func `a crash during the recovery reload shows the failure at once`() {
    var recovery = PageProcessRecovery()
    _ = recovery.processEnded(shown: true, at: 0)
    recovery.reloadStarted()
    let result17 = recovery.processEnded(shown: true, at: 1)
    #expect(result17 == .showFailure)
  }

  @Test func `a parked page waits and reloads when it is shown`() {
    var recovery = PageProcessRecovery()
    let result18 = recovery.processEnded(shown: false, at: 0)
    #expect(result18 == .wait)
    let result19 = recovery.pageShown()
    #expect(result19 == .reload)
  }

  @Test func `the retry window ends after a minute or on a new site`() {
    var recovery = PageProcessRecovery()
    _ = recovery.processEnded(shown: true, at: 0)
    recovery.reloadStarted()
    recovery.loadFinished(at: 1)
    let result20 = recovery.processEnded(shown: true, at: 62)
    #expect(result20 == .reload)
    recovery.reloadStarted()
    recovery.loadFinished(at: 63)
    recovery.pageCommitted(host: "a.com")
    recovery.pageCommitted(host: "b.com")
    let result21 = recovery.processEnded(shown: true, at: 70)
    #expect(result21 == .reload)
  }

  @Test func `a person reload after the failure tries again`() {
    var recovery = PageProcessRecovery()
    _ = recovery.processEnded(shown: true, at: 0)
    recovery.reloadStarted()
    _ = recovery.processEnded(shown: true, at: 1)
    recovery.personReloaded()
    #expect(!recovery.showsFailure)
    let result22 = recovery.pageShown()
    #expect(result22 == .reload)
  }
}

@Suite struct CertificateExceptionTests {
  let leaf = Data([1, 2, 3])

  @Test func `an exception covers only the same host, port, certificate and profile`() throws {
    var exceptions = CertificateExceptions()
    let site = try #require(UntrustedSite(url: URL(string: "https://Expired.badssl.com/path"), certificate: leaf))
    exceptions.allow(site, isPrivate: false)
    #expect(exceptions.allows(host: "expired.badssl.com", port: 443, certificate: leaf, isPrivate: false))
    #expect(!exceptions.allows(host: "expired.badssl.com", port: 8443, certificate: leaf, isPrivate: false))
    #expect(!exceptions.allows(host: "expired.badssl.com", port: 443, certificate: Data([9]), isPrivate: false))
    #expect(!exceptions.allows(host: "expired.badssl.com", port: 443, certificate: leaf, isPrivate: true))
    #expect(!exceptions.allows(host: "expired.badssl.com", port: 443, certificate: nil, isPrivate: false))
    #expect(exceptions.covers(URL(string: "https://expired.badssl.com/other"), isPrivate: false))
    #expect(!exceptions.covers(URL(string: "http://expired.badssl.com/"), isPrivate: false))
  }

  @Test func `incognito exceptions end with the incognito session`() throws {
    var exceptions = CertificateExceptions()
    let site = try #require(UntrustedSite(url: URL(string: "https://a.test"), certificate: leaf))
    exceptions.allow(site, isPrivate: true)
    exceptions.allow(site, isPrivate: false)
    exceptions.forgetPrivate()
    #expect(!exceptions.allows(host: "a.test", port: 443, certificate: leaf, isPrivate: true))
    #expect(exceptions.allows(host: "a.test", port: 443, certificate: leaf, isPrivate: false))
  }

  @Test func `an untrusted site needs https, a host and certificate bytes`() {
    #expect(UntrustedSite(url: URL(string: "http://a.test"), certificate: leaf) == nil)
    #expect(UntrustedSite(url: URL(string: "https://a.test"), certificate: Data()) == nil)
    #expect(UntrustedSite(url: nil, certificate: leaf) == nil)
  }
}

@Suite struct PullRefreshHoldTests {
  @Test func `the spinner ends when a newer navigation commits or loading stops`() {
    var hold = PullRefreshHold()
    hold.pulled(generation: 3)
    let result101 = hold.ends(loading: true, committed: false, generation: 4)
    #expect(!result101)
    let result23 = hold.ends(loading: true, committed: true, generation: 4)
    #expect(result23)
    #expect(!hold.isHolding)
  }

  @Test func `an unstarted reload ends after the grace`() {
    var hold = PullRefreshHold()
    hold.pulled(generation: 3)
    let result102 = hold.ends(loading: false, committed: false, generation: 3)
    #expect(!result102)
    let result24 = hold.endsUnstarted(generation: 3)
    #expect(result24)
    let result103 = hold.endsUnstarted(generation: 3)
    #expect(!result103)
  }
}
