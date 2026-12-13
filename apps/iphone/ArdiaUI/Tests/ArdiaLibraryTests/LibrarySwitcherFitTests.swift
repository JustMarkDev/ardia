import Testing
@testable import ArdiaLibrary

@Suite struct LibrarySwitcherFitTests {
  @Test func selectedNameShowsOnlyWhenItFitsTheToolbar() {
    let roomy = LibrarySwitcherFit.toolbarBudget(windowWidth: 402)
    #expect(roomy == 226)
    #expect(LibrarySwitcherFit.showsName("Bookmarks", fontScale: 1, segments: 3, budget: roomy))
    #expect(!LibrarySwitcherFit.showsName("Bookmarks", fontScale: 1, segments: 3, budget: LibrarySwitcherFit.toolbarBudget(windowWidth: 320)))
    #expect(LibrarySwitcherFit.showsName("History", fontScale: 1, segments: 3, budget: roomy))
    #expect(!LibrarySwitcherFit.showsName("History", fontScale: 1, segments: 3, budget: LibrarySwitcherFit.toolbarBudget(windowWidth: 375)))
    #expect(!LibrarySwitcherFit.showsName("History", fontScale: 1.3, segments: 3, budget: roomy))
  }

  @Test func nameScaleStopsAtTheCap() {
    #expect(LibrarySwitcherFit.nameScale(0.8) == 1)
    #expect(LibrarySwitcherFit.nameScale(1.2) == 1.2)
    #expect(LibrarySwitcherFit.nameScale(3) == 1.3)
    let budget = LibrarySwitcherFit.toolbarBudget(windowWidth: 440)
    #expect(LibrarySwitcherFit.showsName("Downloads", fontScale: 3, segments: 3, budget: budget) == LibrarySwitcherFit.showsName("Downloads", fontScale: 1.3, segments: 3, budget: budget))
  }

  @Test func liftingSelectsTheSegmentUnderTheFingerOrTheNearest() {
    let frames: [LibrarySwitcherFit.Frame?] = [.init(x: 0, width: 44), .init(x: 44, width: 120), .init(x: 164, width: 44)]
    #expect(LibrarySwitcherFit.segment(at: 10, frames: frames) == 0)
    #expect(LibrarySwitcherFit.segment(at: 100, frames: frames) == 1)
    #expect(LibrarySwitcherFit.segment(at: 164, frames: frames) == 2)
    #expect(LibrarySwitcherFit.segment(at: -30, frames: frames) == 0)
    #expect(LibrarySwitcherFit.segment(at: 400, frames: frames) == 2)
    #expect(LibrarySwitcherFit.segment(at: 10, frames: [nil, nil, nil]) == nil)
    #expect(LibrarySwitcherFit.segment(at: 10, frames: [nil, .init(x: 44, width: 44), nil]) == 1)
  }
}
