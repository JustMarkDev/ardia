import ArdiaShell
import Testing

@Suite struct ReadingListMembershipTests {
  let page = "https://example.com/story"

  func loaded(_ saved: Set<String> = []) -> ReadingListMembership {
    var membership = ReadingListMembership()
    let edits = membership.edits
    membership.load(saved, ifUnchangedSince: edits)
    return membership
  }

  @Test func membershipIsWithheldUntilTheListLoads() {
    var membership = ReadingListMembership()
    #expect(!membership.isLoaded)
    #expect(membership.offer(for: page) == .notOffered)
    let edit = membership.toggle(page)
    #expect(edit == nil)
    #expect(membership.offer(for: page) == .notOffered)
  }

  @Test func aLoadedSavedPageOffersRemoval() {
    let membership = loaded([page])
    #expect(membership.isLoaded)
    #expect(membership.offer(for: page) == .offered(isSaved: true))
    #expect(membership.offer(for: "https://example.com/other") == .offered(isSaved: false))
  }

  @Test func aSnapshotOvertakenByAnEditLeavesMembershipUnknown() {
    var membership = ReadingListMembership()
    let stale = membership.edits + 1
    membership.load([page], ifUnchangedSince: stale)
    #expect(!membership.isLoaded)
    #expect(membership.offer(for: page) == .notOffered)
  }

  @Test func aToggleMadeWhileRefreshingSurvivesTheOlderSnapshot() {
    var membership = loaded()
    let before = membership.edits
    let edit = membership.toggle(page)
    #expect(edit?.wasSaved == false)
    membership.load([], ifUnchangedSince: before)
    #expect(membership.isSaved(page))
    if let edit { membership.settle(edit, succeeded: true) }
    let settled = membership.edits
    membership.load([page], ifUnchangedSince: settled)
    #expect(membership.offer(for: page) == .offered(isSaved: true))
  }

  @Test func aFailedWriteRollsBackWhenNoLaterToggleOwnsThePage() throws {
    var membership = loaded()
    let editToggle = membership.toggle(page)
    let edit = try #require(editToggle)
    #expect(membership.isSaved(page))
    membership.settle(edit, succeeded: false)
    #expect(!membership.isSaved(page))
  }

  @Test func aFailedEarlierWriteNeverClobbersALaterToggle() throws {
    var membership = loaded()
    let addToggle = membership.toggle(page)
    let add = try #require(addToggle)
    let removeToggle = membership.toggle(page)
    let remove = try #require(removeToggle)
    #expect(!membership.isSaved(page))
    membership.settle(add, succeeded: false)
    #expect(!membership.isSaved(page))
    membership.settle(remove, succeeded: true)
    #expect(!membership.isSaved(page))
  }

  @Test func aFailedLaterWriteFallsBackToWhatStorageConfirmed() throws {
    var membership = loaded()
    let addToggle = membership.toggle(page)
    let add = try #require(addToggle)
    let removeToggle = membership.toggle(page)
    let remove = try #require(removeToggle)
    membership.settle(add, succeeded: true)
    #expect(!membership.isSaved(page))
    membership.settle(remove, succeeded: false)
    #expect(membership.isSaved(page))
  }

  @Test func whenEveryWriteFailsThePageShowsItsConfirmedState() throws {
    var membership = loaded()
    let addToggle = membership.toggle(page)
    let add = try #require(addToggle)
    let removeToggle = membership.toggle(page)
    let remove = try #require(removeToggle)
    membership.settle(add, succeeded: false)
    membership.settle(remove, succeeded: false)
    #expect(!membership.isSaved(page))
    #expect(membership.offer(for: page) == .offered(isSaved: false))
  }
}
