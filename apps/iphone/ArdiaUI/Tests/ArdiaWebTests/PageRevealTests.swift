import Testing
@testable import ArdiaWeb

@Suite struct PageRevealTests {
  @Test func stalledJavaScriptDoesNotHoldThePreviewPastTheDeadline() async {
    var lateFrame: (@Sendable () -> Void)?
    let start = ContinuousClock.now
    var deadline: ContinuousClock.Instant?
    await PageReveal.wait(forFrames: { lateFrame = $0 }, start: start, timeout: { deadline = $0 })
    #expect(deadline == start + .seconds(3))
    lateFrame?()
  }

  @Test func readyFramesReleaseThePreviewWithoutWaitingForTheDeadline() async {
    let (clock, tick) = AsyncStream<Void>.makeStream()
    defer { tick.finish() }
    await PageReveal.wait(forFrames: { ready in ready() }, timeout: { _ in
      for await _ in clock {}
    })
  }
}
