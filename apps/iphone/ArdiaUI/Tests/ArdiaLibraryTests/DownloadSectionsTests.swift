import Foundation
import Testing
@testable import ArdiaLibrary

nonisolated struct DownloadSectionsTests {
  static let start = Date(timeIntervalSince1970: 1_796_817_600)

  static func item(_ id: String, _ state: DownloadState, expected: Int64? = 1_000_000, received: Int64 = 0, failure: String? = nil) -> DownloadItem {
    DownloadItem(id: id, fileName: "\(id).pdf", mimeType: "application/pdf", expectedBytes: expected, receivedBytes: received, state: state, failure: failure, startedAt: start, finishedAt: state == .finished ? start : nil)
  }

  @Test func `only finished downloads have no section title`() {
    let sections = DownloadSection.group([Self.item("a", .finished), Self.item("b", .finished)])
    #expect(sections.count == 1)
    #expect(sections.first?.title == nil)
  }

  @Test func `in progress is always titled and comes first`() {
    let sections = DownloadSection.group([Self.item("a", .finished), Self.item("b", .running), Self.item("c", .failed)])
    #expect(sections.map(\.kind) == [.inProgress, .failed, .downloaded])
    #expect(sections.allSatisfy { $0.title != nil })
    let alone = DownloadSection.group([Self.item("b", .running)])
    #expect(alone.first?.title == "In Progress")
  }

  @Test func `running detail shows a clamped percentage`() {
    let item = Self.item("a", .running, received: 250_000)
    #expect(DownloadText.detail(item, locale: Locale(identifier: "en_US")).hasPrefix("25% · "))
    #expect(DownloadText.progress(item) == 0.25)
  }

  @Test func `unknown size shows bytes so far`() {
    let item = Self.item("a", .running, expected: nil, received: 0)
    #expect(DownloadText.detail(item) == "Downloading…")
    #expect(DownloadText.progress(item) == nil)
  }

  @Test func `failure shows the reason or a fallback`() {
    #expect(DownloadText.detail(Self.item("a", .failed, failure: "Network lost")) == "Network lost")
    #expect(DownloadText.detail(Self.item("a", .failed, failure: "  ")) == "Couldn’t download")
  }

  @Test(arguments: [("photo.heic", "photo"), ("clip.mov", "film"), ("a.zip", "doc.zipper"), ("notes.txt", "doc")])
  func `symbols follow the file type`(name: String, symbol: String) {
    let item = DownloadItem(id: "x", fileName: name, state: .finished, startedAt: Self.start)
    #expect(DownloadText.symbol(item) == symbol)
  }
}
