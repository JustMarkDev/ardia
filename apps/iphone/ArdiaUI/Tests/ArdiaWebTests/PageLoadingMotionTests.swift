import Testing
@testable import ArdiaWeb

private func creep(_ target: Double) -> Double { PageLoadingMotion.creep(from: target, reduced: false) }

@Suite struct PageLoadingMotionTests {
  @Test func `a navigation shows a sliver at once, before WebKit reports any progress`() {
    var motion = PageLoadingMotion()
    #expect(motion.began(progress: 0, reduced: false) == .start(to: PageLoadingMotion.startShare, creep: creep(PageLoadingMotion.startShare)))
    #expect(motion.phase == .loading)
  }

  @Test func `the line never moves backwards when WebKit's estimate drops on a redirect`() {
    var motion = PageLoadingMotion()
    _ = motion.began(progress: 0.1, reduced: false)
    #expect(motion.progressed(0.6, reduced: false) == .advance(to: 0.6, creep: creep(0.6)))
    #expect(motion.progressed(0.1, reduced: false) == nil, "a redirect restarts WebKit's estimate at 0.1")
    #expect(motion.progressed(0.6, reduced: false) == nil)
    #expect(motion.target == 0.6)
  }

  @Test func `a new navigation starts from the sliver even when WebKit still reports the last page's progress`() {
    var motion = PageLoadingMotion()
    #expect(motion.began(progress: 0.5, reduced: false) == .start(to: PageLoadingMotion.startShare, creep: creep(PageLoadingMotion.startShare)))
    #expect(motion.progressed(0.3, reduced: false) == .advance(to: 0.3, creep: creep(0.3)))
  }

  @Test func `a restart while still loading keeps the line where it is`() {
    var motion = PageLoadingMotion()
    _ = motion.began(progress: 0, reduced: false)
    _ = motion.progressed(0.5, reduced: false)
    #expect(motion.began(progress: 0.1, reduced: false) == .advance(to: 0.5, creep: creep(0.5)))
  }

  @Test func `finishing, stopping and failing all fill the line and fade it once`() {
    var motion = PageLoadingMotion()
    _ = motion.began(progress: 0.3, reduced: false)
    #expect(motion.ended() == .finish)
    #expect(motion.ended() == nil)
    #expect(motion.progressed(1, reduced: false) == nil, "progress after the end does not restart the line")
    motion.faded()
    #expect(motion.phase == .idle)
  }

  @Test func `a new navigation while the line finishes resumes it, so a failure followed by its error page reads as one load`() {
    var motion = PageLoadingMotion()
    _ = motion.began(progress: 0.3, reduced: false)
    _ = motion.ended()
    #expect(motion.began(progress: 0.1, reduced: false) == .resume(to: PageLoadingMotion.startShare, creep: creep(PageLoadingMotion.startShare)))
    motion.faded()
    #expect(motion.phase == .loading, "the old fade finishing does not hide the new load")
  }

  @Test func `an end with no load in flight does nothing`() {
    var motion = PageLoadingMotion()
    #expect(motion.ended() == nil)
    #expect(motion.progressed(0.5, reduced: false) == nil)
  }

  @Test func `showing a tab mid-load snaps to its progress without animating, and an idle tab shows nothing`() {
    var motion = PageLoadingMotion()
    #expect(motion.show(loading: true, progress: 0.42) == .rest(fill: 0.42, shown: true))
    #expect(motion.show(loading: false, progress: 1) == .rest(fill: 0, shown: false))
    #expect(motion.phase == .idle)
  }

  @Test func `Reduce Motion drops the creep, and the creep never passes the ceiling`() {
    #expect(PageLoadingMotion.creep(from: 0.5, reduced: true) == 0.5)
    #expect(PageLoadingMotion.creep(from: 0.95, reduced: false) == 0.95)
    #expect(PageLoadingMotion.creep(from: 0.8, reduced: false) < PageLoadingMotion.creepCeiling)
  }

  @Test func `an advance that lands behind the creep resumes from where the line is shown`() {
    let resumed = PageLoadingMotion.resumed(presented: 0.45, to: 0.4, creep: creep(0.4), reduced: false)
    #expect(resumed.to == 0.45)
    #expect(resumed.creep == creep(0.45))
    #expect(PageLoadingMotion.resumed(presented: 0.2, to: 0.4, creep: creep(0.4), reduced: false) == (to: 0.4, creep: creep(0.4)))
  }

  @Test func `bad estimates from WebKit are clamped`() {
    var motion = PageLoadingMotion()
    _ = motion.began(progress: .nan, reduced: false)
    #expect(motion.target == PageLoadingMotion.startShare)
    #expect(motion.progressed(7, reduced: false) == .advance(to: 1, creep: 1))
  }
}

@Suite struct ProgressGateTests {
  @Test func `progress reaches the page in whole percents at most 30 times a second, and the last value is never lost`() {
    var gate = ProgressGate()
    #expect(gate.offer(0.1, at: 0) == .show(0.1))
    #expect(gate.offer(0.1004, at: 0.001) == .skip)
    let hold = gate.offer(0.123, at: 0.01)
    #expect(hold == .hold(after: ProgressGate.interval - 0.01))
    #expect(gate.offer(0.2, at: 0.02) == .skip)
    #expect(gate.flush(at: 0.034) == 0.2)
    #expect(gate.flush(at: 0.04) == nil)
    #expect(gate.offer(0.3, at: 0.1) == .show(0.3))
  }

  @Test func `a finished load and a new load show at once`() {
    var gate = ProgressGate()
    #expect(gate.offer(0.5, at: 0) == .show(0.5))
    #expect(gate.offer(1, at: 0.001) == .show(1))
    #expect(gate.offer(0.1, at: 0.002) == .show(0.1))
    #expect(gate.offer(.nan, at: 0.003) == .show(0))
  }
}
