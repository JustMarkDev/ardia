import ArdiaShell
import Testing
@testable import ArdiaLibrary

@Suite struct LibraryPagingTests {
  let count = LibrarySection.allCases.count
  let width: Double = 402

  @Test func swipingTowardTheLeadingEdgeMovesForwardInEitherLayoutDirection() {
    #expect(LibraryPaging.forward(-120, rightToLeft: false) == 120)
    #expect(LibraryPaging.forward(120, rightToLeft: false) == -120)
    #expect(LibraryPaging.forward(120, rightToLeft: true) == 120)
    #expect(LibraryPaging.forward(-120, rightToLeft: true) == -120)
  }

  @Test func aSwipeBeginsOnlyTowardASectionThatExists() {
    #expect(LibraryPaging.canBegin(index: 0, count: count, forward: 40))
    #expect(!LibraryPaging.canBegin(index: 0, count: count, forward: -40))
    #expect(LibraryPaging.canBegin(index: 2, count: count, forward: 40))
    #expect(LibraryPaging.canBegin(index: 2, count: count, forward: -40))
    #expect(!LibraryPaging.canBegin(index: count - 1, count: count, forward: 40))
    #expect(LibraryPaging.canBegin(index: count - 1, count: count, forward: -40))
    #expect(!LibraryPaging.canBegin(index: 1, count: count, forward: 0))
    #expect(!LibraryPaging.canBegin(index: 0, count: 1, forward: 40))
  }

  @Test func thePageFollowsTheFingerAndStopsAtItsNeighboursAndTheEnds() {
    #expect(LibraryPaging.position(index: 1, count: count, travel: 0, width: width) == 1)
    #expect(LibraryPaging.position(index: 1, count: count, travel: 201, width: width) == 1.5)
    #expect(LibraryPaging.position(index: 1, count: count, travel: -201, width: width) == 0.5)
    #expect(LibraryPaging.position(index: 1, count: count, travel: 900, width: width) == 2)
    #expect(LibraryPaging.position(index: 1, count: count, travel: -900, width: width) == 0)
    #expect(LibraryPaging.position(index: 0, count: count, travel: -80, width: width) == 0)
    #expect(LibraryPaging.position(index: count - 1, count: count, travel: 80, width: width) == Double(count - 1))
    #expect(LibraryPaging.position(index: 2, count: count, travel: 80, width: 0) == 2)
    #expect(LibraryPaging.position(index: 2, count: count, travel: .nan, width: width) == 2)
    #expect(LibraryPaging.position(index: 9, count: count, travel: 0, width: width) == Double(count - 1))
    #expect(LibraryPaging.position(index: 0, count: 0, travel: 40, width: width) == 0)
  }

  @Test func aSlowDragSettlesOnTheNearestSection() {
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 150, velocity: 0, width: width) == 1)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 250, velocity: 0, width: width) == 2)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: -250, velocity: 0, width: width) == 0)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 250, velocity: 299, width: width) == 2)
  }

  @Test func aFlingMovesOneSectionInItsDirection() {
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 30, velocity: 800, width: width) == 2)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: -30, velocity: -800, width: width) == 0)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 300, velocity: 800, width: width) == 2)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: 300, velocity: -800, width: width) == 1)
    #expect(LibraryPaging.settle(index: 1, count: count, travel: -300, velocity: 800, width: width) == 1)
  }

  @Test func settlingNeverLeavesTheSections() {
    #expect(LibraryPaging.settle(index: 0, count: count, travel: -300, velocity: -2000, width: width) == 0)
    #expect(LibraryPaging.settle(index: count - 1, count: count, travel: 300, velocity: 2000, width: width) == count - 1)
    #expect(LibraryPaging.settle(index: 0, count: count, travel: 5000, velocity: 2000, width: width) == 1)
    #expect(LibraryPaging.settle(index: 2, count: count, travel: 30, velocity: .nan, width: width) == 2)
    #expect(LibraryPaging.settle(index: 0, count: 0, travel: 30, velocity: 900, width: width) == 0)
  }

  @Test func everySectionExceptDownloadsHasASearchField() {
    #expect(LibrarySection.allCases.filter { $0.searchPrompt != nil } == [.history, .bookmarks, .readingList])
    #expect(LibrarySection.history.searchPrompt == "Search History")
    #expect(LibrarySection.bookmarks.searchPrompt == "Search Bookmarks")
    #expect(LibrarySection.readingList.searchPrompt == "Search Reading List")
  }
}
